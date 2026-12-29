//! An associated name belongs to an implementation. An opaque generic
//! parameter gets distinct identities until a concrete witness is chosen.
use super::*;
use ast::AssociatedKind as Member;
use generics::Substitution;

pub(super) fn collect(types: &mut Types) -> Result<()> {
    let source = types.source;
    for view in &source.interfaces {
        for m in &view.associated {
            if types.named(&m.name.text).is_some()
                || source.errors.iter().any(|(n, _)| n.text == m.name.text)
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
            .find(|m| !bound.contains_key(&m.name.text))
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
    for m in &view.associated {
        if types.enums.len() + types.parameters.len() >= 32768 {
            return Err(name
                .span
                .issue(Code::LIMIT, "too many associated projections"));
        }
        let label = format!("{}.{}", types.label(receiver), m.name.text);
        let ty = match &m.kind {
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
