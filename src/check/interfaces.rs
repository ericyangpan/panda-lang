//! Nominal views use a closed tagged representation in a linked program.
//! Only explicit implementation blocks contribute a tag. Dispatch bodies
//! are ordinary checked matches, so both backends use the same call rules.
use super::*;
use ast::{Argument, Function, Implementation, Parameter as Param, Pattern};
use std::collections::BTreeSet;

pub(super) fn member(owner: &str, view: &str, method: &str) -> String {
    format!("{owner} as {view}.{method}")
}

fn implementations<'a>(
    source: &'a ast::Module,
    name: &'a str,
) -> impl Iterator<Item = &'a Implementation> {
    source
        .implementations
        .iter()
        .filter(move |i| i.interface.text == name)
}

fn variant(i: &Implementation) -> Name {
    Name {
        text: format!("$view:{}:{}", i.interface.text, i.owner.text),
        span: i.interface.span,
    }
}

pub(crate) fn layouts(source: &ast::Module) -> Result<Vec<ast::Enum>> {
    let mut names = BTreeSet::new();
    for view in &source.interfaces {
        let name = &view.name.text;
        if !names.insert(name)
            || source.records.iter().any(|r| r.name.text == *name)
            || source.domains.iter().any(|d| d.name.text == *name)
            || source.enums.iter().any(|e| e.name.text == *name)
            || source
                .functions
                .iter()
                .any(|f| f.owner.is_none() && f.name.text == *name)
        {
            return Err(view
                .name
                .span
                .issue(Code::DUPLICATE, "duplicate interface or type name"));
        }
    }
    let mut seen = BTreeMap::new();
    for i in &source.implementations {
        if !names.contains(&i.interface.text) {
            return Err(i.interface.span.issue(
                Code::TYPE,
                format!("'{}' is not an interface", i.interface.text),
            ));
        }
        if source
            .interfaces
            .iter()
            .any(|v| v.name.text == i.interface.text && v.type_level != i.type_level)
        {
            return Err(i
                .interface
                .span
                .issue(Code::TYPE, "implementation has the wrong receiver kind"));
        }
        if names.contains(&i.owner.text) {
            return Err(i
                .owner
                .span
                .issue(Code::TYPE, "an implementation needs a concrete type"));
        }
        if let Some(first) = seen.insert((&i.owner.text, &i.interface.text), i.interface.span) {
            return Err(i
                .interface
                .span
                .issue(Code::DUPLICATE, "duplicate interface implementation")
                .note(first, "first implementation"));
        }
    }
    Ok(source
        .interfaces
        .iter()
        .filter(|view| view.has_layout(source))
        .map(|view| {
            let (variants, payloads) = implementations(source, &view.name.text)
                .map(|i| {
                    (
                        variant(i),
                        vec![Param {
                            label: None,
                            label_required: false,
                            default: None,
                            access: Access::Value,
                            name: Name {
                                text: "$instance".into(),
                                span: i.owner.span,
                            },
                            ty: ast::Type::Named(i.owner.clone()),
                        }],
                    )
                })
                .unzip();
            ast::Enum {
                name: view.name.clone(),
                generics: vec![],
                variants,
                payloads,
            }
        })
        .collect())
}

fn compatible(
    types: &Types,
    needed: &Signature,
    actual: &Signature,
    f: &Function,
    required: &Function,
) -> Result<()> {
    let mismatch = |message: &str| {
        f.name
            .span
            .issue(
                Code::TYPE,
                format!("implementation of '{}' {message}", f.name.text),
            )
            .note(required.name.span, "interface requirement")
    };
    if f.type_method() != required.type_method() {
        return Err(mismatch("has the wrong receiver kind"));
    }
    let skip = usize::from(!f.type_method());
    if needed.rules != actual.rules
        || needed.params[skip..] != actual.params[skip..]
        || (skip == 1 && actual.params[0].1 != needed.params[0].1)
    {
        return Err(mismatch(
            "must preserve parameter labels, types and access, including required labels and defaults",
        ));
    }
    if needed.success != actual.success {
        return Err(mismatch("has an incompatible result"));
    }
    if let Some(set) = actual.failures
        && !needed.failures.is_some_and(|s| {
            types.error_sets[set]
                .iter()
                .all(|v| types.error_sets[s].contains(v))
        })
    {
        return Err(mismatch("declares failures outside the interface contract"));
    }
    let view = &required.owner.as_ref().unwrap().text;
    let allowed = types.aliases.implementation_limit(view, &needed.effects);
    if !actual.effects.is_subset(&allowed) {
        let missing: Vec<_> = actual.effects.difference(&allowed).cloned().collect();
        return Err(f.name.span.issue(Code::EFFECT,format!("implementation of '{}' exceeds the permitted effects with {}",f.name.text,missing.join(", ")))
            .with(json!({"requiredEffects":actual.effects,"missingEffects":missing,"callerEffects":allowed}))
            .note(required.name.span,"interface requirement"));
    }
    if !required.forbids.is_empty() && f.forbids.is_empty() {
        return Err(mismatch("does not preserve the allocation guarantee"));
    }
    Ok(())
}

pub(super) fn validate(
    types: &mut Types,
    signatures: &mut Signatures,
    lifted: &mut closure::Lifted,
) -> Result<()> {
    let source = types.source;
    let views: BTreeSet<_> = source.interfaces.iter().map(|i| &i.name.text).collect();
    if views.is_empty() {
        return Ok(());
    }
    let bounded = types.bounds.clone();
    for (decl, f) in source.functions.iter().enumerate() {
        if let Some(view) = &f.implementation {
            let required = format!("{}.{}", view.text, f.name.text);
            if !signatures.contains_key(&required) {
                return Err(f.name.span.issue(
                    Code::UNKNOWN,
                    format!("no such interface method '{required}'"),
                ));
            }
        } else if f.requirement() {
            let view = &f.owner.as_ref().unwrap().text;
            for (&id, _) in bounded.iter().filter(|(_, v)| *v == view) {
                let ty = Parameter(id);
                let mut sig = requirement(types, f, decl, ty)?;
                bounds::abstract_method(&mut sig, lifted, decl)?;
                signatures.insert(bounds::resolved_key(ty, types, view, &f.name.text), sig);
            }
            for i in implementations(source, view) {
                let method = member(&i.owner.text, view, &f.name.text);
                let actual = signatures.get(&method).ok_or_else(|| {
                    i.interface
                        .span
                        .issue(
                            Code::TYPE,
                            format!("missing implementation of '{}'", f.name.text),
                        )
                        .note(f.name.span, "required method")
                })?;
                let Target::Function(index) = actual.target else {
                    unreachable!()
                };
                let ty = types.named(&i.owner.text).ok_or_else(|| {
                    i.owner
                        .span
                        .issue(Code::UNKNOWN, "unknown implementation type")
                })?;
                let mut needed = requirement(types, f, index, ty)?;
                compatible(types, &needed, actual, &source.functions[index], f)?;
                // Keep the caller's abstract requirement at the call edge.
                // The adapter alone can use the implementation's authority.
                if needed.failures != actual.failures || needed.effects != actual.effects {
                    let target = lifted.base + lifted.functions.len();
                    let body = forward(
                        types,
                        signatures,
                        lifted,
                        &source.functions[index],
                        &needed,
                        actual,
                    )?;
                    lifted.functions.push(Some(body));
                    lifted.witnesses.insert(target, index);
                    needed.target = Target::Function(target);
                }
                signatures.insert(bounds::resolved_key(ty, types, view, &f.name.text), needed);
            }
        } else if let Some(owner) = &f.owner
            && views.contains(&owner.text)
        {
            return Err(owner.span.issue(
                Code::TYPE,
                "ordinary methods require a concrete receiver type",
            ));
        }
    }
    Ok(())
}

impl Checker<'_, '_> {
    pub(super) fn view_candidates(&self, ty: Type, method: &Name) -> Vec<String> {
        let source = self.types.source;
        let owner = self.types.label(ty);
        source
            .interfaces
            .iter()
            .filter(|view| {
                source.visibility(view.name.span) >= source.boundary(method.span, view.name.span)
                    && self
                        .signatures
                        .contains_key(&member(owner, &view.name.text, &method.text))
            })
            .map(|view| view.name.text.clone())
            .collect()
    }

    pub(super) fn as_view(&mut self, input: &ast::Expr, view: &Name, at: Span) -> Result<Expr> {
        let Some(Choice(layout)) = self.types.named(&view.text).filter(|ty| {
            self.types
                .source
                .interfaces
                .iter()
                .any(|i| i.name.text == self.types.label(*ty))
        }) else {
            return Err(view.span.issue(
                Code::TYPE,
                format!("expected an interface, found '{}'", view.text),
            ));
        };
        let value = self.value(input)?;
        let choice = &self.types.choices[&layout];
        let Some((tag, &start)) = choice
            .starts
            .iter()
            .take(choice.starts.len() - 1)
            .enumerate()
            .find(|&(_, &offset)| Value(self.types.records[layout].fields[offset].ty) == value.ty)
        else {
            return Err(view.span.issue(
                Code::TYPE,
                format!(
                    "{} does not implement '{}'",
                    self.types.describe(value.ty),
                    view.text
                ),
            ));
        };
        Ok(Expr::new(
            at,
            Value(Choice(layout)),
            Kind::Call {
                target: Target::Variant {
                    layout,
                    start,
                    tag: tag as i32,
                },
                args: vec![value],
                writes: vec![],
            },
        ))
    }
}

pub(crate) fn expression(span: Span, kind: ast::Kind) -> ast::Expr {
    ast::Expr { span, kind }
}

pub(crate) fn load(name: &Name) -> ast::Expr {
    expression(name.span, ast::Kind::Name(name.clone()))
}

pub(crate) fn assign(name: &Name, mode: ast::Assignment, value: ast::Expr) -> ast::Expr {
    expression(
        name.span,
        ast::Kind::Assign {
            annotation: None,
            mode,
            target: Box::new(load(name)),
            value: Box::new(value),
        },
    )
}

pub(crate) fn argument(value: ast::Expr, label: Option<Name>, access: Access) -> Argument {
    let at = value.span;
    let value = if access == Access::Take {
        expression(at, ast::Kind::Take(Box::new(value)))
    } else {
        value
    };
    Argument {
        label,
        start: at.start,
        range_end: false,
        marker: (access == Access::Mut).then_some(at),
        value,
    }
}

pub(crate) fn call(at: Span, name: String, args: Vec<Argument>, effectful: bool) -> ast::Expr {
    expression(
        at,
        ast::Kind::Call {
            type_args: vec![],
            receiver: None,
            marker: effectful.then_some(at),
            end: at.end,
            chain_end: None,
            name: Name {
                text: name,
                span: at,
            },
            args,
        },
    )
}

fn requirement(types: &mut Types, f: &Function, index: usize, receiver: Type) -> Result<Signature> {
    let sub = associated::members(types, receiver, &f.owner.as_ref().unwrap().text);
    let effects = associated::effects(types, f, &sub)?;
    let mut sig = generics::signature(types, f, index, &sub, effects)?;
    if !f.type_method() {
        sig.params[0].0 = receiver;
        sig.check_layout(types, f.name.span)?;
    }
    Ok(sig)
}

// When an implementation accepts fewer failures than the generic contract,
// adapt its call once. The generic body still observes the declared Result.
fn forward(
    types: &mut Types,
    signatures: &Signatures,
    lifted: &mut closure::Lifted,
    implementation: &Function,
    required: &Signature,
    actual: &Signature,
) -> Result<ir::Function> {
    let mut wrapper = implementation.clone();
    let site = wrapper.name.span;
    let args = wrapper
        .params
        .iter()
        .map(|p| argument(load(&p.name), p.label.clone(), p.access))
        .collect();
    let mut result = call(site, key(implementation), args, !actual.effects.is_empty());
    if actual.failures.is_some() {
        result = expression(site, ast::Kind::Try(Box::new(result)));
    }
    wrapper.body = vec![result];
    let failures = required
        .failures
        .map_or_else(Vec::new, |id| types.error_sets[id].clone());
    Checker::new(
        types,
        signatures,
        failures,
        actual.effects.clone(),
        lifted,
        None,
        None,
    )
    .function(&wrapper, required, None)
}

pub(super) fn dispatch(
    f: &Function,
    source: &ast::Module,
    signatures: &Signatures,
) -> Result<Function> {
    let view = &f.owner.as_ref().unwrap().text;
    let mut arms = vec![];
    let erased = source
        .interfaces
        .iter()
        .any(|i| i.name.text == *view && i.has_layout(source));
    for imp in implementations(source, view).filter(|_| erased) {
        let key = member(&imp.owner.text, view, &f.name.text);
        let sig = &signatures[&key];
        let site = sig.span.unwrap();
        let bound = Name {
            text: "$bound".into(),
            span: site,
        };
        let pattern = Pattern {
            name: variant(imp),
            fields: vec![(
                None,
                Pattern {
                    name: bound.clone(),
                    fields: vec![],
                },
            )],
        };
        let mutable = f.params[0].access == Access::Mut;
        let mut branch = vec![];
        let receiver = if mutable {
            let state = Name {
                text: "$state".into(),
                span: site,
            };
            branch.push(assign(&state, ast::Assignment::Mutable, load(&bound)));
            state
        } else {
            bound
        };
        let mut args = vec![argument(load(&receiver), None, f.params[0].access)];
        for p in &f.params[1..] {
            args.push(argument(load(&p.name), p.label.clone(), p.access));
        }
        let mut result = call(site, key, args, !sig.effects.is_empty());
        if sig.failures.is_some() {
            result = expression(site, ast::Kind::Try(Box::new(result)));
        }
        if mutable {
            // Rebuild the same view only on success. A propagated failure
            // bypasses both write-back and the return of the saved result.
            let output = Name {
                text: "$output".into(),
                span: site,
            };
            branch.push(assign(&output, ast::Assignment::Immutable, result));
            let wrapped = call(
                site,
                variant(imp).text,
                vec![argument(load(&receiver), None, Access::Value)],
                false,
            );
            branch.push(assign(&f.params[0].name, ast::Assignment::Plain, wrapped));
            branch.push(load(&output));
        } else {
            branch.push(result);
        }
        arms.push((pattern, branch));
    }
    let mut dynamic = f.clone();
    let site = f.name.span;
    if !arms.is_empty() {
        dynamic.body.push(expression(
            site,
            ast::Kind::Switch {
                value: Box::new(load(&f.params[0].name)),
                arms,
            },
        ));
    }
    Ok(dynamic)
}
