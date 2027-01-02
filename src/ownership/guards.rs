//! A final, independent rejection can choose the storage for a write.
//! Only the predicate moves. A fallible call still runs exactly once and
//! its failure takes precedence over the rejection in either branch.

use super::{Event, Flow};
use crate::{
    ast::{Access, Op},
    ir::{Block, Collection, Expr, Function, Kind, Place, Target, Ty::Value, Type},
};

pub(super) struct Plan {
    scratch: Type,
    rejected: Block,
}

pub(super) fn plan(flow: &Flow<'_>) -> Option<Plan> {
    let f = flow.function;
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

    let Kind::Try(inner) = &write.kind else {
        return None;
    };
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
    if f.params.get(place.slot) != Some(&Access::Mut)
        || !independent(f, condition, place.slot)
        || !flow.module.scalars(&place.ty).iter().any(|t| t.managed())
        || place.ty.exclusive()
    {
        return None;
    }
    let index = match *target {
        Target::Function(id) => {
            let callee = &flow.module.functions[id];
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
    // Another write to the same parameter already needs a snapshot.
    if flow
        .nodes
        .iter()
        .filter(|n| matches!(n.event, Event::Write(s) | Event::Define(s) if s == place.slot))
        .count()
        != 1
    {
        return None;
    }

    // In the rejecting branch only, direct the update to an owned local.
    // A field projection needs a reference to that field, not its siblings.
    let local = Place::new(f.locals.len(), 0, place.ty);
    let read = Expr::new(args[index].span, Value(place.ty), Kind::Get(place));
    let save = Expr::new(
        write.span,
        Value(Type::Unit),
        Kind::Set(local, Box::new(read)),
    );
    let mut attempt = write.clone();
    let Kind::Try(inner) = &mut attempt.kind else {
        unreachable!()
    };
    let Kind::Call { args, writes, .. } = &mut inner.kind else {
        unreachable!()
    };
    writes[0] = local;
    args[index].kind = match args[index].kind {
        Kind::Get(_) => Kind::Get(local),
        Kind::Borrow(_) => Kind::Borrow(local),
        _ => return None,
    };
    Some(Plan {
        scratch: place.ty,
        rejected: vec![save, attempt],
    })
}

impl Plan {
    pub(super) fn apply(self, f: &mut Function) {
        f.writable.insert(f.locals.len());
        f.locals.push(self.scratch);
        let write = f.body.remove(f.body.len() - 2);
        let Kind::If {
            then, otherwise, ..
        } = &mut f.body.last_mut().unwrap().kind
        else {
            unreachable!()
        };
        then.splice(..0, self.rejected);
        otherwise.push(write);
    }
}

// Keep duplication bounded to plain operands and representation-preserving
// conversions. In particular no nested calls, live views or transfers.
fn operand(e: &Expr) -> bool {
    matches!(e.ty, Value(t) if !t.exclusive() && !t.view())
        && (e.simple_operand()
            || matches!(&e.kind,
            Kind::Call { target: Target::Retype, args, .. } if matches!(args.as_slice(), [a] if a.simple_operand())))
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
