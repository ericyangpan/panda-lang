//! Ownership follows execution order. Build a control-flow graph from the
//! checked expression tree with explicit loop back edges and early exits.

use crate::{
    Code, Span,
    ast::Access,
    diagnostic::Result,
    ir::{self, Collection, Expr, Function, Kind, Loop, Target},
};
use std::collections::BTreeSet;

type Id = usize;

#[derive(Clone, Copy)]
enum Event {
    // Several generated loads can share a span. Identity is used only
    // between analysis and the in-place rewrite of this unchanged tree.
    // These addresses are never dereferenced or emitted.
    Load(ir::Place, *const Expr),
    Read(usize),
    Write(usize),
    Fail,
    Move(usize),
    Define(usize),
    Branch,
    Exit,
}

impl Event {
    fn access(self) -> Option<usize> {
        match self {
            Self::Load(p, _) => Some(p.slot),
            Self::Read(s) | Self::Move(s) | Self::Write(s) => Some(s),
            _ => None,
        }
    }
}

struct Node {
    event: Event,
    span: Span,
    next: Vec<Id>,
}

struct Flow<'a> {
    module: &'a ir::Module,
    function: &'a Function,
    nodes: Vec<Node>,
    loops: Vec<(Id, Id)>,
}

#[derive(Clone, Copy)]
enum CallExit {
    Value,
    Handled(Id),
    Propagated(Id),
}

pub(crate) fn validate(module: &mut ir::Module, last_use: bool) -> Result<()> {
    validate_all(module, last_use, None)
}

pub(crate) fn validate_all(
    module: &mut ir::Module,
    last_use: bool,
    extra: Option<&mut Vec<crate::Diagnostic>>,
) -> Result<()> {
    crate::stack::run(module.deep, || analyze(module, last_use, extra))
}

fn analyze(
    module: &mut ir::Module,
    last_use: bool,
    mut extra: Option<&mut Vec<crate::Diagnostic>>,
) -> Result<()> {
    crate::pil::verify(module, "lowering")?;
    let mut cleanups = vec![];
    let mut transfers = vec![];
    let mut first = None;
    for id in 0..module.functions.len() {
        let (flow, entry) = graph(module, &module.functions[id]);
        let moves = match flow.check(entry, last_use) {
            Ok(moves) => moves,
            Err(e) => {
                let Some(more) = extra.as_deref_mut() else {
                    return Err(e);
                };
                if first.is_some() {
                    more.push(e);
                } else {
                    first = Some(e);
                }
                if more.len() + 1 >= crate::check::MAX_DIAGNOSTICS {
                    break;
                }
                continue;
            }
        };
        // Check the source before rewriting. Load identities and all path
        // facts must be computed afresh for the resulting tree.
        let (flow, moves) = if let Some(plan) = guards::plan(&flow) {
            plan.apply(&mut module.functions[id]);
            let (updated, entry) = graph(module, &module.functions[id]);
            let moves = updated.check(entry, last_use)?;
            (updated, moves)
        } else {
            (flow, moves)
        };
        let function = flow.function;
        let mut drops = vec![];
        for (slot, local) in function.locals.iter().enumerate() {
            if borrowed_exclusive(function, slot) {
                continue;
            }
            for (offset, &ty) in module.scalars(local).iter().enumerate() {
                if ty.managed() {
                    drops.push(ir::Place::new(slot, offset, ty));
                }
            }
        }
        let direct = flow.direct_params();
        transfers.push(flow.transfer_candidates(&direct, last_use));
        cleanups.push((drops, moves, direct, flow.shared_params()));
    }
    // Never apply any ownership plans to a partially checked module.
    if let Some(e) = first {
        return Err(e);
    }
    for (function, (mut drops, moves, direct_params, mut shared)) in
        module.functions.iter_mut().zip(cleanups)
    {
        function.direct_params = direct_params;
        for expr in &mut function.body {
            expr.visit_mut(&mut |item| {
                transfer_locals(item, &transfers, function.params.len(), &function.locals);
                if let Kind::Get(place) = item.kind
                    && moves.contains(&std::ptr::from_ref(item))
                    // Moving one field out of a read-only parameter would
                    // force the caller to retain every sibling as well.
                    && !(shared.contains(&place.slot) && place.ty != function.locals[place.slot])
                {
                    item.kind = Kind::Move(place);
                }
                if let Kind::Move(place) = item.kind {
                    shared.remove(&place.slot);
                }
                // Final reads of owned arrays release the outer array to
                // make a child unique. A read-only parameter can instead
                // keep its caller's reference until the call returns.
                if let Kind::Call {
                    target: Target::Collection(Collection::Read),
                    args,
                    ..
                } = &mut item.kind
                    && let [receiver, index] = args.as_mut_slice()
                    && index.simple_operand()
                    && let Kind::Get(place) = receiver.kind
                    && place.ty.array_element(&module.elements).is_some()
                    && (shared.contains(&place.slot)
                        || !moves.contains(&std::ptr::from_ref(receiver)))
                {
                    receiver.kind = Kind::Borrow(place);
                }
            });
        }
        drops.retain(|p| !shared.contains(&p.slot));
        function.drops = drops;
        function.shared_params = shared;
    }
    crate::pil::verify(module, "ownership")
}

// Earlier ordinary arguments already own their snapshots. A subsequent
// expression could still observe the local, exit a loop or pass a live view.
// Limit this optimization to known independent operands. Verification checks
// every path in the rewritten graph without relying on these syntax tests.
fn transfer_locals(item: &mut Expr, candidates: &[Vec<usize>], params: usize, locals: &[ir::Type]) {
    let Kind::Try(inner) = &mut item.kind else {
        return;
    };
    let Kind::Call {
        target: Target::Function(id),
        args,
        ..
    } = &mut inner.kind
    else {
        return;
    };
    if candidates[*id].is_empty()
        || args
            .iter()
            .any(|a| matches!(a.ty, ir::Ty::Value(t) if t.view()))
    {
        return;
    }
    for &i in &candidates[*id] {
        let Kind::Get(p) = args[i].kind else { continue };
        if p.slot < params || p.offset != 0 || p.ty != locals[p.slot] {
            continue;
        }
        if args[i + 1..]
            .iter()
            .all(|a| a.simple_operand() && !matches!(a.kind, Kind::Get(q) if q.slot == p.slot))
        {
            args[i].kind = Kind::Move(p);
        }
    }
}

fn graph<'a>(module: &'a ir::Module, function: &'a Function) -> (Flow<'a>, Id) {
    let mut flow = Flow {
        module,
        function,
        nodes: vec![],
        loops: vec![],
    };
    let end = flow.add(Event::Exit, Span { start: 0, end: 0 }, vec![]);
    let entry = flow.block(&function.body, end);
    (flow, entry)
}

/// Reconstruct the graph from the transformed tree. No decision (including
/// last use) from the optimization pass serves as evidence for this check.
pub(crate) fn verify_after(module: &ir::Module) -> Result<()> {
    for f in &module.functions {
        let (flow, entry) = graph(module, f);
        flow.definitions(entry)?;
        flow.check_results(entry)?;
        flow.check_views()?;
        flow.atomicity(entry)?;
        flow.moves(false)?;
        if !f.direct_params.is_subset(&flow.direct_params()) {
            return Err(flow.nodes[entry]
                .span
                .issue(Code::PIL, "invalid direct mutation plan"));
        }
        if !f.shared_params.is_subset(&flow.shared_params()) {
            return Err(flow.nodes[entry]
                .span
                .issue(Code::PIL, "invalid shared input plan"));
        }
    }
    Ok(())
}

mod definitions;
mod guards;
mod results;

fn borrowed_exclusive(f: &Function, slot: usize) -> bool {
    f.locals[slot].exclusive() && matches!(f.params.get(slot), Some(Access::Value | Access::Mut))
}

impl Flow<'_> {
    fn check(&self, entry: Id, last_use: bool) -> Result<BTreeSet<*const Expr>> {
        self.check_results(entry)?;
        self.check_views()?;
        self.atomicity(entry)?;
        self.moves(last_use)
    }

    fn add(&mut self, event: Event, span: Span, next: Vec<Id>) -> Id {
        let index = self.nodes.len();
        self.nodes.push(Node { event, span, next });
        index
    }

    // Build backwards so the successor of each normally completing expression
    // is known before handling its conditional, break and continue edges.
    fn block(&mut self, block: &[Expr], mut next: Id) -> Id {
        for expr in block.iter().rev() {
            next = self.expr(expr, next);
        }
        next
    }

    fn borrowed_source(&self, expr: &Expr) -> Option<usize> {
        match &expr.kind {
            Kind::Borrow(p) => Some(p.slot),
            Kind::Get(p) => self
                .function
                .view_sources
                .get(&p.slot)
                .map(|owner| owner.slot),
            Kind::Try(inner) => self.borrowed_source(inner),
            Kind::Sequence(body) => self.borrowed_source(body.last()?),
            Kind::Call {
                target: Target::Collection(Collection::View | Collection::Slice),
                args,
                ..
            } => self.borrowed_source(&args[0]),
            _ => None,
        }
    }

    // The source of a view stays live through the operation consuming it,
    // including later arguments and the next iterator step.
    fn hold_source(&mut self, expr: &Expr, next: Id) -> Id {
        match self.borrowed_source(expr) {
            Some(slot) => self.add(Event::Read(slot), expr.span, vec![next]),
            None => next,
        }
    }

    fn expr(&mut self, expr: &Expr, next: Id) -> Id {
        let span = expr.span;
        match &expr.kind {
            Kind::Get(p) => {
                let tail = self.hold_source(expr, next);
                self.add(Event::Load(*p, std::ptr::from_ref(expr)), span, vec![tail])
            }
            Kind::Borrow(p) => self.add(Event::Read(p.slot), span, vec![next]),
            Kind::Move(p) => self.add(Event::Move(p.slot), span, vec![next]),
            Kind::Set(p, value) => {
                let event = if p.offset == 0 && p.ty == self.function.locals[p.slot] {
                    Event::Define(p.slot)
                } else {
                    // A field update cannot restore a moved record.
                    Event::Write(p.slot)
                };
                let write = self.add(event, span, vec![next]);
                self.expr(value, write)
            }
            Kind::Binary(_, left, right) => {
                let right = self.expr(right, next);
                self.expr(left, right)
            }
            Kind::Call { .. } => self.call(expr, next, CallExit::Value),
            Kind::Sequence(body) => self.block(body, next),
            Kind::Field(inner, _) | Kind::Discard(inner) => self.expr(inner, next),
            Kind::Try(value) => {
                let fail = self.add(Event::Fail, span, vec![]);
                if matches!(value.kind, Kind::Call { .. }) {
                    self.call(value, next, CallExit::Propagated(fail))
                } else {
                    self.outcome(value, next, fail)
                }
            }
            Kind::Fail(value) => {
                let fail = self.add(Event::Fail, span, vec![]);
                self.expr(value, fail)
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                let yes = self.block(then, next);
                let no = self.block(otherwise, next);
                let branch = self.add(Event::Branch, span, vec![yes, no]);
                self.expr(condition, branch)
            }
            Kind::Switch {
                value,
                arms,
                fallback,
            } => {
                let mut edges = vec![self.block(fallback, next)];
                for (_, arm) in arms {
                    edges.push(self.block(arm, next));
                }
                let branch = self.add(Event::Branch, span, edges);
                self.expr(value, branch)
            }
            Kind::Match {
                value,
                slot,
                error_slot,
                ok,
                err,
            } => {
                let mut yes = self.block(ok, next);
                if let Some(slot) = slot {
                    yes = self.add(Event::Define(*slot), span, vec![yes]);
                }
                let mut no = self.block(err, next);
                if let Some(slot) = error_slot {
                    no = self.add(Event::Define(*slot), span, vec![no]);
                }
                self.outcome(value, yes, no)
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => {
                let header = self.add(Event::Branch, span, vec![]);
                let natural = self.block(otherwise, next);
                self.loops.push((header, next));
                let body = self.block(body, header);
                self.loops.pop();
                let edge = match control {
                    Loop::Forever => body,
                    Loop::While(condition) => {
                        let branch = self.add(Event::Branch, span, vec![body, natural]);
                        self.expr(condition, branch)
                    }
                    Loop::For(slot, values) => {
                        let bind = self.add(Event::Define(*slot), span, vec![body]);
                        let step = self.hold_source(values, bind);
                        self.nodes[header].next = vec![step, natural];
                        // The iterator source runs once, outside the back edge.
                        return self.expr(values, header);
                    }
                };
                self.nodes[header].next.push(edge);
                header
            }
            Kind::Break(value) => {
                let exit = self.loops.last().unwrap().1;
                if let Some(value) = value {
                    self.expr(value, exit)
                } else {
                    exit
                }
            }
            Kind::Continue => self.loops.last().unwrap().0,
            Kind::Unreachable => self.add(Event::Exit, expr.span, vec![]),
            Kind::Int(_)
            | Kind::Float(_)
            | Kind::Decimal(_)
            | Kind::Text(_)
            | Kind::Bool(_)
            | Kind::Unit
            | Kind::Tag(_)
            | Kind::Array(_) => next,
        }
    }

    fn outcome(&mut self, value: &Expr, yes: Id, no: Id) -> Id {
        if matches!(value.kind, Kind::Call { .. }) {
            return self.call(value, yes, CallExit::Handled(no));
        }
        if let Kind::Sequence(body) = &value.kind {
            let (last, prefix) = body.split_last().unwrap();
            let next = self.outcome(last, yes, no);
            return self.block(prefix, next);
        }
        let branch = self.add(Event::Branch, value.span, vec![yes, no]);
        self.expr(value, branch)
    }

    fn call(&mut self, expr: &Expr, next: Id, exit: CallExit) -> Id {
        let Kind::Call {
            target,
            args,
            writes,
        } = &expr.kind
        else {
            unreachable!()
        };
        // A fallible operation writes only on success. A function returning
        // an ordinary Result commits on *both* result variants.
        let conditional = match target {
            Target::Collection(Collection::Write) => true,
            Target::Function(i) => self.module.functions[*i].fails,
            _ => false,
        };
        let failure = match exit {
            CallExit::Value => None,
            CallExit::Handled(err) | CallExit::Propagated(err) => Some(err),
        };
        // Only an immediate try can make the old local unobservable on
        // failure. All other paths retain the read below, so a forged move
        // fails the ordinary use-after-move proof.
        let module = self.module;
        let transferred = |ordinal: usize| {
            matches!(exit, CallExit::Propagated(_))
                && conditional
                && matches!(target, Target::Function(i)
                    if matches!(args[module.functions[*i].mutable_params[ordinal]].kind, Kind::Move(_)))
        };
        let mut start = next;
        if let Some(err) = failure
            && !conditional
        {
            start = self.add(Event::Branch, expr.span, vec![start, err]);
        }
        for (ordinal, place) in writes.iter().enumerate() {
            let write = if transferred(ordinal) {
                Event::Define(place.slot)
            } else {
                Event::Write(place.slot)
            };
            start = self.add(write, expr.span, vec![start]);
        }
        if let Some(err) = failure
            && conditional
        {
            start = self.add(Event::Branch, expr.span, vec![start, err]);
        }
        // An input stays live while later arguments are evaluated. A
        // failure edge also needs the original value for conditional calls.
        for (ordinal, place) in writes.iter().enumerate() {
            if !transferred(ordinal) {
                start = self.add(Event::Read(place.slot), expr.span, vec![start]);
            }
        }
        for arg in args {
            start = self.hold_source(arg, start);
        }
        for arg in args.iter().rev() {
            start = self.expr(arg, start);
        }
        start
    }

    fn check_views(&self) -> Result<()> {
        if self.function.view_sources.is_empty() {
            return Ok(());
        }
        // Follow each use back to its defining borrow. This explicitly
        // handles loops, conditional exits, and rebindings across iterations.
        let mut prev = vec![vec![]; self.nodes.len()];
        let mut uses = std::collections::BTreeMap::<usize, Vec<Id>>::new();
        for (id, node) in self.nodes.iter().enumerate() {
            for &next in &node.next {
                prev[next].push(id);
            }
            let slot = match node.event {
                Event::Load(p, _) => p.slot,
                Event::Read(s) => s,
                _ => continue,
            };
            if self.function.view_sources.contains_key(&slot) {
                uses.entry(slot).or_default().push(id);
            }
        }
        let mut visited = vec![None; self.nodes.len()];
        let mut pending = vec![];
        for (view, reads) in uses {
            let owner = self.function.view_sources[&view].slot;
            for use_id in reads {
                pending.push(use_id);
                while let Some(id) = pending.pop() {
                    if visited[id] == Some(view) {
                        continue;
                    }
                    visited[id] = Some(view);
                    let node = &self.nodes[id];
                    match node.event {
                        Event::Define(slot) if slot == view => continue,
                        Event::Write(slot) | Event::Move(slot) | Event::Define(slot)
                            if slot == owner =>
                        {
                            return Err(node
                                .span
                                .issue(
                                    Code::BORROW,
                                    "cannot change or move the source of a live view",
                                )
                                .note(self.nodes[use_id].span, "view is used here"));
                        }
                        _ => pending.extend(prev[id].iter().copied()),
                    }
                }
            }
        }
        Ok(())
    }

    // A callee that may need rollback normally receives its own snapshot.
    // At a propagating call the caller's local can supply that reference.
    // Success returns a replacement and failure destroys the caller's frame.
    fn transfer_candidates(&self, direct: &BTreeSet<usize>, last_use: bool) -> Vec<usize> {
        let f = self.function;
        if !last_use || !f.fails {
            return vec![];
        }
        f.mutable_params
            .iter()
            .copied()
            .filter(|&i| {
                let ty = f.locals[i];
                !direct.contains(&i)
                    && !ty.exclusive()
                    && self.module.scalars(&ty).iter().any(|t| t.managed())
            })
            .collect()
    }

    // A read-only helper can leave arrays owned by the caller. Exclude
    // writes, including those through helper calls, so an earlier release
    // never competes with a write that could need unique storage.
    fn shared_params(&self) -> BTreeSet<usize> {
        let f = self.function;
        if !f.mutable_params.is_empty() {
            return BTreeSet::new();
        }
        let mut shared: BTreeSet<_> = f
            .params
            .iter()
            .enumerate()
            .filter_map(|(i, access)| {
                let scalars = self.module.scalars(&f.locals[i]);
                (*access == Access::Value
                    && scalars
                        .iter()
                        .any(|s| s.array_element(&self.module.elements).is_some())
                    && !scalars.iter().any(|s| s.exclusive() || s.view()))
                .then_some(i)
            })
            .collect();
        if !shared.is_empty() {
            for node in &self.nodes {
                match node.event {
                    Event::Write(_) => return BTreeSet::new(),
                    Event::Define(slot) | Event::Move(slot) => {
                        shared.remove(&slot);
                    }
                    _ => {}
                }
            }
        }
        shared
    }

    // A managed value can temporarily transfer its reference to a callee
    // if no write to it can precede a recoverable exit. Mark the entire
    // predecessor cone of escaping failures once, including loop back edges.
    // Calls split successful writes from failed attempts in `call` above.
    fn direct_params(&self) -> BTreeSet<usize> {
        let f = self.function;
        let mut direct: BTreeSet<_> = f
            .mutable_params
            .iter()
            .copied()
            .filter(|&slot| {
                let ty = f.locals[slot];
                !ty.exclusive() && self.module.scalars(&ty).iter().any(|t| t.managed())
            })
            .collect();
        if direct.is_empty() || !f.fails {
            return direct;
        }
        let mut before = vec![vec![]; self.nodes.len()];
        let mut pending = Vec::new();
        for (id, node) in self.nodes.iter().enumerate() {
            for &edge in &node.next {
                before[edge].push(id);
            }
            if matches!(node.event, Event::Fail) {
                pending.push(id);
            }
        }
        let mut seen = vec![false; self.nodes.len()];
        while let Some(id) = pending.pop() {
            if std::mem::replace(&mut seen[id], true) {
                continue;
            }
            if let Event::Write(slot) | Event::Define(slot) = self.nodes[id].event {
                direct.remove(&slot);
                if direct.is_empty() {
                    break;
                }
            }
            pending.extend(&before[id]);
        }
        direct
    }

    fn atomicity(&self, entry: Id) -> Result<()> {
        // Value parameters are protected by success-only write-back. An
        // exclusive collection aliases its caller and cannot be snapshotted.
        if !self.function.fails
            || !self
                .function
                .mutable_params
                .iter()
                .any(|&slot| self.function.locals[slot].exclusive())
        {
            return Ok(());
        }
        let mut visited = vec![[false; 2]; self.nodes.len()];
        let mut pending = vec![(entry, None)];
        while let Some((id, mut first)) = pending.pop() {
            let state = &mut visited[id][usize::from(first.is_some())];
            if *state {
                continue;
            }
            *state = true;
            let node = &self.nodes[id];
            match node.event {
                Event::Write(slot) if borrowed_exclusive(self.function, slot) => {
                    first.get_or_insert(node.span);
                }
                Event::Fail => {
                    if let Some(at) = first {
                        return Err(node.span.issue(Code::ATOMICITY,
                        "failure can escape after modifying a borrowed exclusive collection")
                        .note(at,"first possible in-place write, check all failures before this point"));
                    }
                }
                _ => {}
            }
            pending.extend(node.next.iter().map(|&child| (child, first)));
        }
        Ok(())
    }

    fn moves(&self, optimize: bool) -> Result<BTreeSet<*const Expr>> {
        // Most final reads have no lower-numbered successor reading the
        // same slot. Exclude this fast path if any back edge can reach it.
        let mut first = vec![usize::MAX; self.function.locals.len()];
        let mut reach = Vec::with_capacity(self.nodes.len());
        let mut high = 0;
        for (id, node) in self.nodes.iter().enumerate() {
            if let Some(slot) = node.event.access() {
                first[slot] = first[slot].min(id);
            }
            for &edge in &node.next {
                high = high.max(edge + 1);
            }
            reach.push(high);
        }
        let mut visited = vec![0; self.nodes.len()];
        let mut pending = Vec::new();
        let mut moves = BTreeSet::new();
        for (index, node) in self.nodes.iter().enumerate().rev() {
            let (slot, explicit) = match node.event {
                Event::Define(slot) | Event::Move(slot)
                    if borrowed_exclusive(self.function, slot) =>
                {
                    return Err(node.span.issue(
                        Code::BORROW,
                        "cannot replace or move a borrowed exclusive collection",
                    ));
                }
                Event::Load(p, _) if self.module.scalars(&p.ty).iter().any(|t| t.exclusive()) => {
                    return Err(node.span.issue(
                        Code::TAKE,
                        "this value owns exclusive storage and cannot be copied, use take to transfer it",
                    ));
                }
                Event::Move(slot) => (slot, true),
                Event::Load(p, _)
                    if optimize && self.module.scalars(&p.ty).iter().any(|t| t.managed()) =>
                {
                    (p.slot, false)
                }
                _ => continue,
            };
            if self.function.params.get(slot) == Some(&Access::Mut) {
                if !explicit {
                    continue;
                }
                return Err(node.span.issue(
                    Code::TAKE,
                    "cannot take ownership of a mutable parameter or receiver",
                ));
            }
            let mut last = true;
            pending.clear();
            if reach[index] > first[slot] {
                pending.extend(node.next.iter().copied());
            }
            while let Some(id) = pending.pop() {
                if visited[id] == index + 1 {
                    continue;
                }
                visited[id] = index + 1;
                let later = &self.nodes[id];
                if matches!(later.event,Event::Define(s) if s==slot) {
                    continue;
                }
                if later.event.access() == Some(slot) {
                    if explicit {
                        return Err(later
                            .span
                            .issue(Code::MOVE, "use after move")
                            .note(node.span, "ownership transferred here"));
                    }
                    last = false;
                    break;
                }
                pending.extend(later.next.iter().copied());
            }
            if !explicit && last {
                let Event::Load(_, expression) = node.event else {
                    unreachable!()
                };
                moves.insert(expression);
            }
        }
        Ok(moves)
    }
}
