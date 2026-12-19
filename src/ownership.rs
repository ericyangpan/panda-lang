//! Ownership follows execution order. Build a control-flow graph from the
//! checked expression tree with explicit loop back edges and early exits.

use crate::{
    Code, Span,
    ast::Access,
    diagnostic::Result,
    ir::{self, Block, Expr, Function, Kind, Loop},
};

type Id = usize;

#[derive(Clone, Copy)]
enum Event {
    Read(usize),
    Move(usize),
    Define(usize),
    Branch,
    Exit,
}

struct Node {
    event: Event,
    span: Span,
    next: Vec<Id>,
}

struct Flow<'a> {
    function: &'a Function,
    nodes: Vec<Node>,
    loops: Vec<(Id, Id)>,
}

pub(crate) fn validate(module: &mut ir::Module) -> Result<()> {
    let mut cleanups = vec![];
    for function in module.functions.iter().chain([&module.script]) {
        let mut flow = Flow {
            function,
            nodes: vec![],
            loops: vec![],
        };
        let end = flow.add(Event::Exit, Span { start: 0, end: 0 }, vec![]);
        flow.block(&function.body, end);
        flow.check_moves()?;
        let mut drops = vec![];
        for (slot, local) in function.locals.iter().enumerate() {
            for (offset, &ty) in module.scalars(local).iter().enumerate() {
                if ty.managed() {
                    drops.push(ir::Place { slot, offset, ty });
                }
            }
        }
        cleanups.push(drops);
    }
    for (function, drops) in module
        .functions
        .iter_mut()
        .chain([&mut module.script])
        .zip(cleanups)
    {
        function.drops = drops;
    }
    Ok(())
}

impl Flow<'_> {
    fn add(&mut self, event: Event, span: Span, next: Vec<Id>) -> Id {
        let index = self.nodes.len();
        self.nodes.push(Node { event, span, next });
        index
    }

    // Build backwards so the successor of each normally completing expression
    // is known before handling its conditional, break and continue edges.
    fn block(&mut self, block: &Block, mut next: Id) -> Id {
        for expr in block.iter().rev() {
            next = self.expr(expr, next);
        }
        next
    }

    fn expr(&mut self, expr: &Expr, next: Id) -> Id {
        let span = expr.span;
        match &expr.kind {
            Kind::Get(p) | Kind::Borrow(p) => self.add(Event::Read(p.slot), span, vec![next]),
            Kind::Move(p) => self.add(Event::Move(p.slot), span, vec![next]),
            Kind::Set(p, value) => {
                let event = if p.offset == 0 && p.ty == self.function.locals[p.slot] {
                    Event::Define(p.slot)
                } else {
                    // A field update cannot restore a moved record.
                    Event::Read(p.slot)
                };
                let write = self.add(event, span, vec![next]);
                self.expr(value, write)
            }
            Kind::Binary(_, left, right) => {
                let right = self.expr(right, next);
                self.expr(left, right)
            }
            Kind::Call { args, .. } => {
                let mut start = next;
                for arg in args.iter().rev() {
                    start = self.expr(arg, start);
                }
                start
            }
            Kind::Field(inner, _) | Kind::Try(inner) => self.expr(inner, next),
            Kind::Fail(value) => {
                let fail = self.add(Event::Exit, span, vec![]);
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
                let branch = self.add(Event::Branch, span, vec![yes, no]);
                self.expr(value, branch)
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
                        self.nodes[header].next = vec![bind, natural];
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
            Kind::Int(_) | Kind::Bool(_) | Kind::Unit | Kind::Tag(_) | Kind::Array(_) => next,
        }
    }

    fn check_moves(&self) -> Result<()> {
        let mut visited = vec![0; self.nodes.len()];
        let mut pending = Vec::new();
        for (index, node) in self.nodes.iter().enumerate().rev() {
            let Event::Move(slot) = node.event else {
                continue;
            };
            if self.function.params.get(slot) == Some(&Access::Mut) {
                return Err(node.span.issue(
                    Code::TAKE,
                    "cannot take ownership of a mutable parameter or receiver",
                ));
            }
            pending.extend(node.next.iter().copied());
            while let Some(id) = pending.pop() {
                if visited[id] == index + 1 {
                    continue;
                }
                visited[id] = index + 1;
                let later = &self.nodes[id];
                match later.event {
                    Event::Define(s) if s == slot => continue,
                    Event::Read(s) | Event::Move(s) if s == slot => {
                        return Err(later
                            .span
                            .issue(Code::MOVE, "use after move")
                            .note(node.span, "ownership transferred here"));
                    }
                    _ => pending.extend(later.next.iter().copied()),
                }
            }
        }
        Ok(())
    }
}
