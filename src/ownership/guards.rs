//! Choose storage for an update followed by an independent rejection.
//! Only the predicate moves. A fallible call still runs once, and its
//! failure takes precedence over the rejection in either branch.

use super::{Event, graph};
use crate::{
    ast::{Access, Op},
    ir::{Collection, Expr, Function, Kind, Module, Place, Target, Ty::Value, Type},
};
use std::collections::BTreeMap;

pub(super) fn optimize(module: &mut Module) {
    let mut variants = BTreeMap::new();
    // Inspect only the original functions. A rejection variant is shared
    // across call sites and is never itself a specialization candidate.
    for id in 0..module.functions.len() {
        let f = &module.functions[id];
        let Some(update) = candidate(module, f) else {
            continue;
        };
        let (flow, entry) = graph(module, f);
        // Leave invalid source intact for the ordinary diagnostic pass.
        // Another write to this parameter already needs a snapshot.
        let slot = update.place.slot;
        let mut writes = flow
            .nodes
            .iter()
            .filter(|n| matches!(n.event, Event::Write(s) | Event::Define(s) if s == slot));
        if writes.nth(1).is_some() || flow.check(entry, false).is_err() {
            continue;
        }

        let rejected = rejecting_path(module, id, update, &mut variants);
        let f = &mut module.functions[id];
        let write = f.body.remove(f.body.len() - 2);
        let guard = f.body.last_mut().unwrap();
        let Kind::If {
            then, otherwise, ..
        } = &mut guard.kind
        else {
            unreachable!()
        };
        then.splice(..0, rejected);
        otherwise.push(write);
    }
}

struct Update {
    place: Place,
    // The writable operand of an immediate try. An infallible store can
    // instead be delayed in full until the predicate accepts it.
    checked: Option<usize>,
}

// A rejected update owns only the affected field. Intermediate writes in
// a helper cannot change the caller, even if the helper also fails.
fn rejecting_path(
    module: &mut Module,
    id: usize,
    update: Update,
    variants: &mut BTreeMap<usize, usize>,
) -> Vec<Expr> {
    let Some(index) = update.checked else {
        return vec![];
    };
    let f = &module.functions[id];
    let local = Place::new(f.locals.len(), 0, update.place.ty);
    let mut attempt = f.body[f.body.len() - 2].clone();
    let Kind::Try(inner) = &mut attempt.kind else {
        unreachable!()
    };
    let Kind::Call {
        target,
        args,
        writes,
    } = &mut inner.kind
    else {
        unreachable!()
    };
    if let Target::Function(callee) = target {
        *callee = *variants
            .entry(*callee)
            .or_insert_with(|| without_store(module, *callee));
    }
    let read = Expr::new(args[index].span, Value(local.ty), Kind::Get(update.place));
    args[index].kind = match target {
        Target::Collection(_) => Kind::Borrow(local),
        _ => Kind::Get(local),
    };
    writes[0] = local;
    let f = &mut module.functions[id];
    f.writable.insert(local.slot);
    f.locals.push(local.ty);
    let save = Expr::new(
        attempt.span,
        Value(Type::Unit),
        Kind::Set(local, Box::new(read)),
    );
    vec![save, attempt]
}

fn candidate(module: &Module, f: &Function) -> Option<Update> {
    let [.., write, guard] = f.body.as_slice() else {
        return None;
    };
    let Kind::If {
        condition,
        then,
        otherwise,
    } = &guard.kind
    else {
        return None;
    };
    if !otherwise.is_empty()
        || !matches!(then.as_slice(), [Expr { kind: Kind::Fail(e), .. }] if matches!(e.kind, Kind::Tag(_)))
        || write.ty != Value(Type::Unit)
    {
        return None;
    }
    let update = match &write.kind {
        Kind::Try(inner) => checked_call(module, inner)?,
        _ => Update {
            place: store(module, write)?,
            checked: None,
        },
    };
    let p = update.place;
    let lanes = module.scalars(&p.ty);
    (f.params.get(p.slot) == Some(&Access::Mut)
        && lanes.iter().all(|t| !t.exclusive() && !t.view())
        && lanes.iter().any(|t| t.managed())
        && independent(f, condition, p.slot))
    .then_some(update)
}

fn checked_call(module: &Module, inner: &Expr) -> Option<Update> {
    let Kind::Call {
        target,
        args,
        writes,
    } = &inner.kind
    else {
        return None;
    };
    let &[place] = writes.as_slice() else {
        return None;
    };
    let index = match *target {
        Target::Function(id) => {
            let callee = &module.functions[id];
            if !callee.fails || !callee.effects.is_empty() || callee.params.contains(&Access::Take)
            {
                return None;
            }
            callee.mutable_params[0]
        }
        Target::Collection(Collection::Write) => 0,
        _ => return None,
    };
    if args
        .iter()
        .enumerate()
        .any(|(i, arg)| i != index && !operand(arg))
    {
        return None;
    }
    Some(Update {
        place,
        checked: Some(index),
    })
}

// An empty effects list is not a proof that an arbitrary function
// terminates. Recognize only primitive stores and the bundled Map setter.
fn store(module: &Module, expr: &Expr) -> Option<Place> {
    match &expr.kind {
        Kind::Set(p, value) if operand(value) => Some(*p),
        Kind::Call {
            target,
            args,
            writes,
        } if args.iter().skip(1).all(operand) => {
            let &[p] = writes.as_slice() else { return None };
            match *target {
                Target::Collection(Collection::Fill) => Some(p),
                Target::Function(id) if module.map_setters.contains(&id) => Some(p),
                _ => None,
            }
        }
        _ => None,
    }
}

// Keep the helper's complete validation prefix and contract, including
// every try and fail. Only the final unobservable store is absent.
fn without_store(module: &mut Module, id: usize) -> usize {
    let f = &module.functions[id];
    let Some(p) = f.body.last().and_then(|e| store(module, e)) else {
        return id;
    };
    if p.slot != f.mutable_params[0] || p.ty.exclusive() || !f.result_bindings.is_empty() {
        return id;
    }
    let (flow, entry) = graph(module, f);
    // Cap code growth for helpers with large validation prefixes.
    if flow.nodes.len() > 64 || flow.check(entry, false).is_err() {
        return id;
    }
    let mut variant = f.clone();
    variant.body.last_mut().unwrap().kind = Kind::Unit;
    let index = module.functions.len();
    let declaration = module.specializations.get(&id).copied().unwrap_or(id);
    module.specializations.insert(index, declaration);
    module.functions.push(variant);
    index
}

// Plain operands and representation-preserving conversions only. This
// excludes nested calls, live views and transfers.
fn operand(e: &Expr) -> bool {
    if !matches!(e.ty, Value(t) if !t.exclusive() && !t.view()) {
        return false;
    }
    match &e.kind {
        Kind::Call {
            target: Target::Retype,
            args,
            ..
        } => matches!(args.as_slice(), [a] if a.simple_operand()),
        _ => e.simple_operand(),
    }
}

fn independent(f: &Function, e: &Expr, slot: usize) -> bool {
    let scalar = |v: &Expr| match v.kind {
        Kind::Get(p) => p.slot != slot && !f.writable.contains(&p.slot),
        Kind::Int(_) => true,
        _ => false,
    };
    match &e.kind {
        Kind::Get(_) => scalar(e),
        Kind::Binary(
            Op::Less | Op::LessEqual | Op::Greater | Op::GreaterEqual | Op::Equal,
            a,
            b,
        ) => a.ty == Value(Type::Int) && b.ty == a.ty && scalar(a) && scalar(b),
        _ => false,
    }
}
