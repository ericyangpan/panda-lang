use super::*;

fn fits(branch: Ty, expected: Ty) -> bool {
    branch == Never || branch == expected
}

// A Borrow leaves an unowned handle on the operand stack. It is valid
// only as the direct input to an operation that will not release it.
type Operand<'a> = (&'a Expr, Option<Ty>, bool);

fn push<'a>(stack: &mut Vec<Operand<'a>>, body: &'a Block, exit: Option<Ty>) {
    stack.extend(body.iter().rev().map(|e| (e, exit, false)));
}

impl Check<'_> {
    pub(super) fn literal(self, kind: &Kind, t: Ty) -> bool {
        match kind {
            Kind::Int(n) => match t {
                Value(Int) => true,
                Value(Domain { id, text: false }) => self.module.domains[id]
                    .bounds
                    .is_none_or(|(a, b)| (a..=b).contains(n)),
                _ => false,
            },
            Kind::Float(_) => t == Value(Float),
            Kind::Decimal(bits) => {
                t == Value(Decimal)
                    && crate::decimal::Decimal::unpack(*bits as i64, (*bits >> 64) as i64).is_some()
            }
            Kind::Bool(_) => t == Value(Bool),
            Kind::Text(_) => matches!(t,Value(ty) if self.underlying(ty)==Text),
            Kind::Array(_) => t == Value(ArrayInt),
            Kind::Unit => t == Value(Unit),
            _ => false,
        }
    }

    pub(super) fn place(self, f: &Function, p: Place) -> bool {
        self.projection(f, p, false)
    }

    pub(super) fn destination(self, f: &Function, p: Place, initializing: bool) -> bool {
        if p.immutable.is_some() {
            return false;
        }
        if initializing && p.offset == 0 && f.locals.get(p.slot) == Some(&p.ty) {
            // Check that a let is defined only once in the control-flow graph.
            return true;
        }
        f.writable.contains(&p.slot) && self.projection(f, p, true)
    }

    fn projection(self, f: &Function, p: Place, write: bool) -> bool {
        let Some(&root) = f.locals.get(p.slot) else {
            return false;
        };
        if !self.valid(p.ty) {
            return false;
        }
        if root == p.ty && p.offset == 0 {
            return true;
        }
        // Scalar lanes alone cannot distinguish a Decimal from two Ints.
        // Follow declared fields, accounting for empty fields sharing offsets.
        let mut todo = vec![(root, p.offset)];
        let mut seen = BTreeSet::new();
        while let Some((ty, offset)) = todo.pop() {
            let (Record(id) | Choice(id)) = ty else {
                continue;
            };
            if !seen.insert((id, offset)) {
                continue;
            }
            for field in &self.module.records[id].fields {
                if field.offset > offset {
                    break;
                }
                if write && !field.mutable {
                    continue;
                }
                let delta = offset - field.offset;
                if delta == 0 && field.ty == p.ty {
                    return true;
                }
                if delta <= self.module.scalars(&field.ty).len() {
                    todo.push((field.ty, delta));
                }
            }
        }
        false
    }

    pub(super) fn errors_fit(self, ty: Ty, set: usize) -> bool {
        let Some(allowed) = self.module.error_sets.get(set) else {
            return false;
        };
        match ty {
            Value(Enum(i)) => allowed.contains(&i),
            Value(Errors(i)) => self
                .module
                .error_sets
                .get(i)
                .is_some_and(|source| source.iter().all(|e| allowed.contains(e))),
            _ => false,
        }
    }

    pub(super) fn body(self, id: usize, f: &Function, facts: &mut Facts) -> Result<()> {
        let m = self.module;
        let mut work = vec![];
        // A mutable argument must keep its original place throughout the
        // remaining operands. Verify this again after any PIL rewrite.
        let mut reservations: Vec<(usize, Option<&Expr>, Place)> = vec![];
        push(&mut work, &f.body, None);
        while let Some((e, exit, accepts_borrow)) = work.pop() {
            let base = work.len();
            while reservations.last().is_some_and(|&(end, _, _)| end > base) {
                reservations.pop();
            }
            let at = e.span;
            let t = e.ty;
            if at.start > at.end {
                return Err(self.error(ZERO, "reversed source range"));
            }
            if matches!(t,Value(t) if !self.valid(t)) {
                return Err(self.error(at, "unresolved expression type"));
            }
            facts.graphemes |= t == Value(Graphemes);
            facts.unicode |= matches!(t, Value(Scalars | Graphemes));
            if matches!(e.kind, Kind::Borrow(_)) && !accepts_borrow {
                return Err(self.error(at, "borrow used where an owned value is required"));
            }
            let mut nested = |child| work.push((child, exit, false));
            let valid = match &e.kind {
                Kind::Int(_)
                | Kind::Float(_)
                | Kind::Decimal(_)
                | Kind::Bool(_)
                | Kind::Text(_)
                | Kind::Array(_)
                | Kind::Unit => self.literal(&e.kind, t),
                Kind::Tag(tag) => {
                    matches!(t,Value(Enum(i)) if m.enums[i].variants.iter().any(|(_,n)|n==tag))
                }
                Kind::Get(p) | Kind::Move(p) | Kind::Borrow(p) => {
                    t == Value(p.ty)
                        && self.place(f, *p)
                        && !(matches!(e.kind, Kind::Move(_)) && p.ty.view())
                }
                Kind::Set(p, value) => {
                    nested(value);
                    self.destination(f, *p, true) && value.ty == Value(p.ty) && t == Value(Unit)
                }
                Kind::Field(record, offset) => {
                    nested(record);
                    matches!((record.ty,t),(Value(Record(i)),Value(ty)) if m.records.get(i).is_some_and(|r|
                        r.fields.iter().any(|f|f.offset==*offset && f.ty==ty)))
                }
                Kind::Sequence(block) => {
                    // Text views may bind a temporary and then borrow it.
                    for (i, value) in block.iter().enumerate().rev() {
                        work.push((
                            value,
                            exit,
                            accepts_borrow && t == Value(Text) && i + 1 == block.len(),
                        ));
                    }
                    !block.is_empty() && tail(block) == t
                }
                Kind::Binary(op, a, b) => {
                    nested(a);
                    nested(b);
                    a.ty == b.ty && self.binary(*op, a.ty, t)
                }
                Kind::Call {
                    target,
                    args,
                    writes,
                } => {
                    let valid = self.call((id, f), e, *target, args, writes, facts)?;
                    if valid {
                        for (index, arg) in args.iter().enumerate().rev() {
                            let accepts = self.borrow_operand(*target, index, arg.ty);
                            work.push((arg, exit, accepts));
                        }
                    }
                    valid
                }
                Kind::Loop {
                    control,
                    body,
                    otherwise,
                } => {
                    let natural = match control {
                        Loop::Forever => otherwise.is_empty(),
                        Loop::While(test) => {
                            nested(test);
                            test.ty == Value(Bool) && fits(tail(otherwise), t)
                        }
                        Loop::For(i, source) => {
                            work.push((
                                source,
                                exit,
                                matches!(source.ty, Value(ty) if ty.exclusive()),
                            ));
                            let item = match source.ty {
                                Value(Scalars | Graphemes) => Some(Text),
                                Value(t) => t.row_element(&m.elements).filter(|t| !t.exclusive()),
                                Never => None,
                            }
                            .ok_or_else(|| self.error(at, "invalid iteration source"))?;
                            f.locals.get(*i) == Some(&item) && fits(tail(otherwise), t)
                        }
                    };
                    push(&mut work, otherwise, exit);
                    push(&mut work, body, Some(t));
                    natural && fits(tail(body), Value(Unit))
                }
                Kind::Break(value) => {
                    if let Some(v) = value {
                        nested(v);
                    }
                    t == Never && exit == Some(value.as_deref().map_or(Value(Unit), |v| v.ty))
                }
                Kind::Continue => exit.is_some() && t == Never,
                Kind::Unreachable => t == Never,
                Kind::If {
                    condition,
                    then,
                    otherwise,
                } => {
                    nested(condition);
                    push(&mut work, then, exit);
                    push(&mut work, otherwise, exit);
                    condition.ty == Value(Bool) && fits(tail(then), t) && fits(tail(otherwise), t)
                }
                Kind::Try(value) => {
                    nested(value);
                    matches!(value.ty,Value(Outcome(i)) if m.outcomes.get(i).is_some_and(|o|
                        t==Value(o.success)&& f.failures.is_some_and(|set|self.errors_fit(Value(Errors(o.errors)),set))))
                }
                Kind::Discard(value) => {
                    nested(value);
                    t == Value(Unit) && !matches!(value.ty, Value(Outcome(_)))
                }
                Kind::Fail(value) => {
                    nested(value);
                    t == Never && f.failures.is_some_and(|s| self.errors_fit(value.ty, s))
                }
                Kind::Switch {
                    value,
                    arms,
                    fallback,
                } => {
                    nested(value);
                    let mut tags = BTreeSet::new();
                    for (tag, body) in arms {
                        if !tags.insert(*tag) || !fits(tail(body), t) {
                            return Err(self.error(at, "duplicate case or invalid switch exit"));
                        }
                        push(&mut work, body, exit);
                    }
                    push(&mut work, fallback, exit);
                    if !self.exhaustive(f, value, tags) {
                        return Err(self.error(at, "missing or unknown switch case"));
                    }
                    fits(tail(fallback), t)
                }
                Kind::Match {
                    error_slot,
                    value,
                    slot,
                    ok,
                    err,
                } => {
                    nested(value);
                    push(&mut work, ok, exit);
                    push(&mut work, err, exit);
                    let Value(Outcome(index)) = value.ty else {
                        return Err(self.error(at, "match requires a Result"));
                    };
                    let Some(o) = m.outcomes.get(index) else {
                        return Err(self.error(at, "invalid match result index"));
                    };
                    let error = match m.error_sets[o.errors].as_slice() {
                        [id] => Enum(*id),
                        _ => Errors(o.errors),
                    };
                    slot.is_none_or(|i| f.locals.get(i) == Some(&o.success))
                        && error_slot.is_none_or(|i| f.locals.get(i) == Some(&error))
                        && fits(tail(ok), t)
                        && fits(tail(err), t)
                }
            };
            if valid {
                let conflicts = |p| {
                    reservations
                        .iter()
                        .any(|&(_, arg, q)| arg.is_none() && self.overlaps(p, q))
                };
                let changes: &[Place] = match &e.kind {
                    Kind::Move(p) | Kind::Set(p, _) => std::slice::from_ref(p),
                    Kind::Call { writes, .. } => writes,
                    _ => &[],
                };
                if changes.iter().copied().any(conflicts) {
                    return Err(self.error(at, "change to an earlier mutable argument"));
                }
                // The operand itself can transfer a local to a fallible
                // callee. Its reservation constrains all later operands.
                for (_, arg, _) in &mut reservations {
                    if arg.is_some_and(|a| std::ptr::eq(a, e)) {
                        *arg = None;
                    }
                }
                if let Kind::Call {
                    target,
                    args,
                    writes,
                } = &e.kind
                {
                    let params: &[usize] = match target {
                        Target::Function(id) => &m.functions[*id].mutable_params,
                        _ => &[0],
                    };
                    for (&slot, &place) in params.iter().zip(writes) {
                        reservations.push((base, Some(&args[slot]), place));
                    }
                }
            }
            if !valid {
                let message = match e.kind {
                    Kind::Call { target, .. } => {
                        format!("invalid {target:?} call, arguments or result")
                    }
                    Kind::Set(..) => "invalid assignment or destination".into(),
                    Kind::Get(_) | Kind::Borrow(_) | Kind::Move(_) => {
                        "invalid local projection or ownership".into()
                    }
                    Kind::Try(_) | Kind::Fail(_) => {
                        "failure not covered by the function contract".into()
                    }
                    _ => "inconsistent instruction type or control flow".into(),
                };
                return Err(self.error(at, &message));
            }
            if crate::check::costs::allocation(e).is_some() {
                facts.allocations.entry(id).or_insert(at);
            }
        }
        Ok(())
    }

    // Exhaustive matches encode the last case as the fallback. A tagged
    // payload stores a local ordinal, plain enums use global tag identities.
    fn exhaustive(self, f: &Function, value: &Expr, mut tags: BTreeSet<i32>) -> bool {
        let m = self.module;
        if let Kind::Get(p) | Kind::Move(p) = &value.kind
            && let Some(Choice(i)) = f.locals.get(p.slot)
            && m.records[*i]
                .fields
                .last()
                .is_some_and(|field| field.offset == p.offset && field.ty == p.ty)
        {
            let n = m.variants[i].len() - 1;
            return n > 0 && tags.into_iter().eq(0..(n - 1) as i32);
        }
        let types = match &value.ty {
            Value(Enum(i)) => std::slice::from_ref(i),
            Value(Errors(i)) => {
                let Some(set) = m.error_sets.get(*i) else {
                    return false;
                };
                set
            }
            _ => return false,
        };
        let mut cases = types
            .iter()
            .flat_map(|&i| m.enums.get(i).into_iter().flat_map(|e| &e.variants));
        cases.next_back().is_some() && cases.all(|(_, tag)| tags.remove(tag)) && tags.is_empty()
    }

    fn binary(self, op: Op, operand: Ty, t: Ty) -> bool {
        let comparison = matches!(
            op,
            Op::Equal | Op::Less | Op::Greater | Op::LessEqual | Op::GreaterEqual
        );
        match operand {
            Value(Bool) => op == Op::Equal && t == Value(Bool),
            Value(Float) => {
                !matches!(op, Op::Floor | Op::Mod)
                    && t == Value(if comparison { Bool } else { Float })
            }
            Value(Int) if comparison => t == Value(Bool),
            Value(Int) => {
                use crate::numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION, OVERFLOW};
                let errors: &[i32] = match op {
                    Op::Div => &[OVERFLOW, DIVISION_BY_ZERO, INEXACT_DIVISION],
                    Op::Floor => &[OVERFLOW, DIVISION_BY_ZERO],
                    Op::Mod => &[DIVISION_BY_ZERO],
                    _ => &[OVERFLOW],
                };
                self.numeric_result(t, Int, errors)
            }
            _ => false,
        }
    }
}
