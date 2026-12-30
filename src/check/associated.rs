//! An associated name belongs to an implementation. An opaque generic
//! parameter gets distinct identities until a concrete witness is chosen.
use super::*;
use ast::AssociatedKind as Member;
use generics::Substitution;

pub(super) fn collect(types: &mut Types) -> Result<()> {
    let source = types.source;
    for view in &source.interfaces {
        for m in &view.associated {
            if let Member::Effects { within, .. } = &m.kind {
                types.aliases.ceiling(within)?;
            }
            if types.named(&m.name.text).is_some()
                || source
                    .errors
                    .iter()
                    .chain(&source.effects)
                    .any(|(n, _)| n.text == m.name.text)
            {
                return Err(m.name.span.issue(
                    Code::DUPLICATE,
                    "associated declaration shadows a visible name",
                ));
            }
        }
    }
    for imp in &source.implementations {
        let view = source
            .interfaces
            .iter()
            .find(|v| v.name.text == imp.interface.text)
            .unwrap();
        let receiver = types.named(&imp.owner.text).ok_or_else(|| {
            imp.owner
                .span
                .issue(Code::UNKNOWN, "unknown implementation type")
        })?;
        let mut bound = Substitution::new();
        let mut effects = HashMap::new();
        for m in &imp.associated {
            let Some(req) = view.associated.iter().find(|r| r.name.text == m.name.text) else {
                return Err(m
                    .name
                    .span
                    .issue(Code::UNKNOWN, "unknown associated declaration"));
            };
            let ty = match (&req.kind, &m.kind) {
                (Member::Alias(None), Member::Alias(Some(t))) => {
                    types.substitute(t, &HashMap::from([("Self".to_owned(), receiver)]))?
                }
                (
                    Member::Effects { within, .. },
                    Member::Effects {
                        value: Some(names), ..
                    },
                ) => {
                    let allowed = types.aliases.ceiling(within)?;
                    let actual = types.aliases.expand(names)?;
                    if !actual.is_subset(&allowed) {
                        return Err(m.name.span.issue(Code::EFFECT,"associated effects exceed the declared ceiling")
                            .with(json!({"requiredEffects":actual,"callerEffects":allowed,"missingEffects":actual.difference(&allowed).collect::<Vec<_>>()}))
                            .note(req.name.span,"declared ceiling"));
                    }
                    effects.insert(m.name.text.clone(), actual);
                    continue;
                }
                (Member::Errors(_), Member::Errors(errors)) => {
                    let id = types.errors(errors)?.ok_or_else(|| {
                        m.name
                            .span
                            .issue(Code::TYPE, "expected at least one error type")
                    })?;
                    Errors(id)
                }
                _ => {
                    return Err(m
                        .name
                        .span
                        .issue(Code::TYPE, "associated declaration has the wrong kind")
                        .note(req.name.span, "required here"));
                }
            };
            bound.insert(m.name.text.clone(), ty);
        }
        if let Some(m) = view
            .associated
            .iter()
            .find(|m| !bound.contains_key(&m.name.text) && !effects.contains_key(&m.name.text))
        {
            return Err(imp
                .interface
                .span
                .issue(
                    Code::TYPE,
                    format!("missing associated declaration '{}'", m.name.text),
                )
                .note(m.name.span, "required here"));
        }
        types
            .associated_effects
            .insert((receiver, view.name.text.clone()), effects);
        types
            .associated
            .insert((receiver, view.name.text.clone()), bound);
    }
    Ok(())
}

pub(super) fn opaque(types: &mut Types, receiver: Type, name: &Name) -> Result<()> {
    let view = types
        .source
        .interfaces
        .iter()
        .find(|i| i.name.text == name.text)
        .unwrap();
    let mut bound = Substitution::new();
    let mut effects = HashMap::new();
    for m in &view.associated {
        if types.enums.len() + types.parameters.len() >= 32768 {
            return Err(name
                .span
                .issue(Code::LIMIT, "too many associated projections"));
        }
        let label = format!("{}.{}", types.label(receiver), m.name.text);
        let ty = match &m.kind {
            Member::Effects { .. } => {
                effects.insert(
                    m.name.text.clone(),
                    Effects::from([format!("$associated|{label}")]),
                );
                continue;
            }
            Member::Alias(_) => {
                let id = types.parameters.len();
                types.parameters.push(label);
                Parameter(id)
            }
            Member::Errors(_) => {
                let id = types.enums.len();
                // This tag has no constructor. Generic code may propagate
                // the error or bind the whole payload, never manufacture it.
                types.enums.push(ir::Enum {
                    name: label,
                    variants: vec![(format!("$opaque{id}"), -(id as i32) - 1)],
                });
                Errors(types.intern_errors(vec![id]))
            }
        };
        bound.insert(m.name.text.clone(), ty);
    }
    types
        .associated_effects
        .insert((receiver, view.name.text.clone()), effects);
    types
        .associated
        .insert((receiver, view.name.text.clone()), bound);
    Ok(())
}

pub(super) fn members(types: &Types, receiver: Type, view: &str) -> Substitution {
    let mut sub = types
        .associated
        .get(&(receiver, view.to_owned()))
        .cloned()
        .unwrap_or_default();
    sub.insert("Self".to_owned(), receiver);
    sub
}

pub(super) fn project(
    types: &Types,
    f: &ast::Function,
    sub: &mut Substitution,
    at: Span,
) -> Result<()> {
    for (parameter, bound) in &f.bounds {
        let Some(&ty) = sub.get(parameter) else {
            continue;
        };
        let Some(values) = types.associated.get(&(ty, bound.text.clone())) else {
            if codec::supports(types, ty, &bound.text) {
                continue;
            }
            return Err(at
                .issue(
                    Code::TYPE,
                    format!("{} does not implement '{}'", types.label(ty), bound.text),
                )
                .note(bound.span, "required by this bound"));
        };
        for (member, &value) in values {
            sub.insert(format!("{parameter}.{member}"), value);
        }
    }
    Ok(())
}

/// Bind an effect projection to this exact parameter, not to the set of
/// operations its interface might permit. A ceiling never grants authority.
pub(super) fn effects(types: &mut Types, f: &ast::Function, sub: &Substitution) -> Result<Effects> {
    let mut effects = Effects::new();
    for name in &f.effects {
        let required = if let Some((prefix, item)) = name.text.split_once('.')
            && let Some(view) = f.bounds.get(prefix)
        {
            let receiver = sub[prefix];
            let set = types
                .associated_effects
                .get(&(receiver, view.text.clone()))
                .and_then(|bindings| bindings.get(item))
                .ok_or_else(|| {
                    name.span.issue(
                        Code::UNKNOWN,
                        format!("unknown associated effect '{}'", name.text),
                    )
                })?;
            Some(set)
        } else if let Some(receiver) = sub.get("Self")
            && let Some(view) = f
                .implementation
                .as_ref()
                .or_else(|| f.owner.as_ref().filter(|_| f.requirement()))
        {
            types
                .associated_effects
                .get(&(*receiver, view.text.clone()))
                .and_then(|bindings| bindings.get(&name.text))
        } else {
            None
        };
        if let Some(set) = required {
            effects.extend(set.iter().cloned());
        } else {
            effects.extend(types.aliases.expand(std::slice::from_ref(name))?);
        }
    }
    Ok(effects)
}
