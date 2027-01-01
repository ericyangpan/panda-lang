use super::*;
use crate::{
    ir::{Collection, Numeric},
    numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION, NONFINITE, OVERFLOW, PRECISION_LOSS},
};

fn signature(args: &[Expr], types: &[Type]) -> bool {
    args.iter()
        .map(|e| e.ty)
        .eq(types.iter().copied().map(Value))
}

fn matches_write(expr: &Expr, place: Place) -> bool {
    matches!(expr.kind,Kind::Get(p)|Kind::Borrow(p) if p==place)
}

impl Check<'_> {
    pub(super) fn borrow_operand(self, target: Target, index: usize, ty: Ty) -> bool {
        use Collection::*;
        match target {
            Target::Collection(
                View | Slice | Length | Read | Append | PopOwned | TrimLast | Fill | Write,
            ) => index == 0,
            Target::Function(id) => {
                matches!(ty, Value(t) if t.exclusive())
                    && self.module.functions[id].params[index] != Access::Take
            }
            _ => false,
        }
    }

    pub(super) fn overlaps(self, p: Place, q: Place) -> bool {
        let width = |ty: Type| self.module.scalars(&ty).len().max(1);
        p.slot == q.slot && p.offset < q.offset + width(q.ty) && q.offset < p.offset + width(p.ty)
    }

    pub(super) fn numeric_result(self, t: Ty, ok: Type, tags: &[i32]) -> bool {
        if tags.is_empty() {
            return t == Value(ok);
        }
        let Value(Outcome(i)) = t else { return false };
        let out = &self.module.outcomes[i];
        let errors = &self.module.error_sets[out.errors];
        out.success == ok
            && errors.len() == tags.len()
            && tags.iter().all(|&tag| errors.contains(&(tag as usize - 1)))
    }

    pub(super) fn call(
        self,
        caller: (usize, &Function),
        e: &Expr,
        target: Target,
        args: &[Expr],
        writes: &[Place],
        facts: &mut Facts,
    ) -> Result<bool> {
        let (id, f) = caller;
        let m = self.module;
        let t = e.ty;
        let at = e.span;
        if args
            .iter()
            .any(|a| !matches!(a.ty,Value(v) if self.valid(v)))
            || writes.iter().any(|p| !self.destination(f, *p, false))
        {
            return Err(self.error(at, "invalid argument or write-back destination"));
        }
        for (i, p) in writes.iter().enumerate() {
            if writes[..i].iter().any(|&q| self.overlaps(*p, q)) {
                return Err(self.error(at, "overlapping mutable arguments"));
            }
        }
        let mutates = matches!(
            target,
            Target::Collection(
                Collection::Append
                    | Collection::PopOwned
                    | Collection::TrimLast
                    | Collection::Fill
                    | Collection::Write
            )
        );
        if mutates {
            if writes.len() != 1
                || !matches!(args.first().map(|a| &a.kind), Some(Kind::Borrow(p)) if *p == writes[0])
            {
                return Ok(false);
            }
        } else if !matches!(target, Target::Function(_)) && !writes.is_empty() {
            return Ok(false);
        }
        let result = match target {
            Target::Host(host @ Host::Standard(op)) => {
                let c = op.contract();
                if c.effect.is_some_and(|effect| !f.allowed.contains(effect)) {
                    return Err(self.error(at, "host effect exceeds the caller contract"));
                }
                facts.hosts.insert(host);
                args.len() == c.inputs.len()
                    && args
                        .iter()
                        .zip(c.inputs)
                        .all(|(a, (lane, _))| a.ty == Value(lane.ty()))
                    && self.numeric_result(t, c.output.ty(), c.failure.as_slice())
            }
            Target::Host(host) => {
                use Host::*;
                let effect = match host {
                    PrintInt | PrintFloat | PrintText | PrintDecimal | ReadStdin | ReadLine => {
                        "Console"
                    }
                    ReadFile | ReadFileBytes => "FileSystem.Read",
                    CreateFile => "FileSystem.Write",
                    NetworkRequest => "Network",
                    _ => return Ok(false),
                };
                if !f.allowed.contains(effect) {
                    return Err(self.error(at, "host effect exceeds the caller contract"));
                }
                facts.hosts.insert(host);
                if matches!(host, PrintInt | PrintFloat | PrintText | PrintDecimal) {
                    facts.allocations.entry(id).or_insert(at);
                }
                match host {
                    PrintInt => signature(args, &[Int]) && t == Value(Unit),
                    PrintFloat => signature(args, &[Float]) && t == Value(Unit),
                    PrintText => signature(args, &[Text]) && t == Value(Unit),
                    PrintDecimal => signature(args, &[Decimal]) && t == Value(Unit),
                    ReadLine => {
                        let Value(Outcome(i)) = t else {
                            return Ok(false);
                        };
                        let success = self.module.outcomes[i].success;
                        args.is_empty()
                            && self.option(Value(success)) == Some(Text)
                            && self.numeric_result(t, success, &[crate::records::INPUT_TAG])
                    }
                    ReadStdin => {
                        args.is_empty()
                            && self.numeric_result(t, Text, &[crate::records::INPUT_TAG])
                    }
                    CreateFile => {
                        signature(args, &[Text, ViewByte])
                            && self.numeric_result(t, Unit, &[crate::records::FILE_TAG])
                    }
                    ReadFile => {
                        signature(args, &[Text])
                            && self.numeric_result(t, Text, &[crate::records::FILE_TAG])
                    }
                    ReadFileBytes => {
                        signature(args, &[Text])
                            && self.numeric_result(t, BufferByte, &[crate::records::FILE_TAG])
                    }
                    NetworkRequest => {
                        signature(args, &[Text])
                            && self.numeric_result(t, Text, &[crate::records::NETWORK_TAG])
                    }
                    _ => false,
                }
            }
            Target::Function(index) => {
                let Some(callee) = m.functions.get(index) else {
                    return Err(self.error(at, "unresolved call target"));
                };
                facts.calls[id].push((index, at));
                if !callee.effects.is_subset(&f.allowed) {
                    return Err(self.error(at, "call effects exceed the caller contract"));
                }
                if args.len() != callee.params.len()
                    || callee.locals.len() < args.len()
                    || !signature(args, &callee.locals[..args.len()])
                    || callee.mutable_params.len() != writes.len()
                    || !callee.mutable_params.iter().zip(writes).all(|(&i, p)| {
                        args.get(i).is_some_and(|a| {
                            matches_write(a, *p)
                                && (p.ty.exclusive() || matches!(a.kind, Kind::Get(_)))
                                || (self.pass != "lowering"
                                    && callee.fails
                                    && !callee.direct_params.contains(&i)
                                    && matches!(a.kind, Kind::Move(q) if q == *p)
                                    && p.slot >= f.params.len()
                                    && p.offset == 0
                                    && p.ty == f.locals[p.slot]
                                    && !p.ty.exclusive()
                                    && m.scalars(&p.ty).iter().any(|t| t.managed()))
                        })
                    })
                {
                    return Ok(false);
                }
                match callee.failures {
                    None => t == Value(callee.result),
                    Some(set) => {
                        matches!(t,Value(Outcome(i)) if m.outcomes[i].success==callee.result && m.outcomes[i].errors==set)
                    }
                }
            }
            Target::Assert => signature(args, &[Bool]) && t == Value(Unit),
            Target::Retype => {
                matches!((args,t),([a],Value(v)) if matches!(a.ty,Value(x) if self.underlying(x)==self.underlying(v)))
            }
            Target::Proven { op, lower, upper } => {
                if !self.proof(op, args, lower, upper) {
                    return Err(self.error(at, "invalid arithmetic interval witness"));
                }
                t == Value(Int)
            }
            Target::TextCompare { .. } => signature(args, &[Text, Text]) && t == Value(Bool),
            Target::Constructor => {
                matches!(t,Value(Record(i)) if m.records[i].fields.iter().map(|field|Value(field.ty)).eq(args.iter().map(|a|a.ty)))
            }
            Target::Variant { layout, start, tag } => {
                if t != Value(Choice(layout)) {
                    return Ok(false);
                }
                let starts = &m.variants[&layout];
                tag >= 0
                    && starts.get(tag as usize) == Some(&start)
                    && starts.get(tag as usize + 1) == Some(&(start + args.len()))
                    && args
                        .iter()
                        .enumerate()
                        .all(|(i, a)| a.ty == Value(m.records[layout].fields[start + i].ty))
            }
            Target::Success => {
                matches!(t,Value(Outcome(i)) if signature(args,&[m.outcomes[i].success]))
            }
            Target::Failure(success) => {
                matches!(t,Value(Outcome(i)) if m.outcomes[i].success==success && args.len()==1 && self.errors_fit(args[0].ty,m.outcomes[i].errors))
            }
            Target::Require => {
                matches!(t,Value(Outcome(i)) if args.len()==2 && self.option(args[0].ty)==Some(m.outcomes[i].success)
                &&self.errors_fit(args[1].ty,m.outcomes[i].errors))
            }
            Target::Numeric(op) => {
                if let Some(host) = op.host() {
                    facts.hosts.insert(host);
                }
                self.numeric(op, args, t)
            }
            Target::Collection(op) => {
                if op == Collection::TrimLast
                    && !matches!(
                        m.library.get(&id),
                        Some(&"pop!" | &"remove!" | &"truncate!" | &"clear!")
                    )
                {
                    return Ok(false);
                }
                facts.unicode |= op == Collection::Words;
                self.collection(op, args, t)
            }
            Target::Json(op) => {
                facts.hosts.insert(Host::Json);
                let lane = crate::check::codec::lane;
                args.len()==op.inputs().len() && args.iter().zip(op.inputs()).all(|(a,&input)|
                    matches!(a.ty,Value(actual) if self.underlying(actual)==lane(input)))
                    &&self.numeric_result(t,lane(op.output()),op.failure().as_slice())
            }
        };
        Ok(result)
    }

    // A child proof is checked at that child's own instruction. Use exact
    // wide endpoints so even a corrupted multiplication cannot overflow.
    fn proof(self, op: Op, args: &[Expr], lower: i64, upper: i64) -> bool {
        let bounds = |e: &Expr| match (e.ty, &e.kind) {
            (Value(Int), Kind::Int(n)) => Some((*n, *n)),
            (
                Value(Int),
                Kind::Call {
                    target: Target::Proven { lower, upper, .. },
                    ..
                },
            ) => Some((*lower, *upper)),
            (Value(Int), _) => Some((i64::MIN, i64::MAX)),
            (Value(Domain { id, text: false }), _) if !self.module.domains[id].nominal => {
                self.module.domains[id].bounds
            }
            _ => None,
        };
        let [a, b] = args else { return false };
        let (Some((lo, hi)), Some((l, r))) = (bounds(a), bounds(b)) else {
            return false;
        };
        let allowed = i128::from(lower)..=i128::from(upper);
        for x in [lo, hi].map(i128::from) {
            for y in [l, r].map(i128::from) {
                let z = match op {
                    Op::Add => x + y,
                    Op::Sub => x - y,
                    Op::Mul => x * y,
                    _ => return false,
                };
                if !allowed.contains(&z) {
                    return false;
                }
            }
        }
        true
    }

    pub(super) fn numeric(self, op: Numeric, args: &[Expr], t: Ty) -> bool {
        use crate::decimal as d;
        use Numeric::*;
        let cast = |src, dest, errors: &[i32]| {
            signature(args, &[src]) && self.numeric_result(t, dest, errors)
        };
        let rounding = |src, dest, round, errors: &[i32]| {
            cast(
                src,
                dest,
                if round {
                    &errors[..errors.len() - 1]
                } else {
                    errors
                },
            )
        };
        match op {
            FloatToInt { round } => {
                rounding(Float, Int, round, &[OVERFLOW, NONFINITE, PRECISION_LOSS])
            }
            FloatToDecimal { round } => rounding(
                Float,
                Decimal,
                round,
                &[OVERFLOW, NONFINITE, PRECISION_LOSS],
            ),
            IntToFloat { round } => rounding(Int, Float, round, &[PRECISION_LOSS]),
            DecimalToFloat { round } => rounding(Decimal, Float, round, &[PRECISION_LOSS]),
            IntToDecimal => cast(Int, Decimal, &[]),
            DecimalToInt { round } => rounding(Decimal, Int, round, &[OVERFLOW, PRECISION_LOSS]),
            DecimalCompare(op) => {
                signature(args, &[Decimal, Decimal])
                    && matches!(
                        op,
                        Op::Less | Op::Greater | Op::LessEqual | Op::GreaterEqual | Op::Equal
                    )
                    && t == Value(Bool)
            }
            DecimalArithmetic { operation, scale } => {
                let errors: &[i32] = match operation {
                    d::ADD | d::SUB | d::MUL => &[OVERFLOW, PRECISION_LOSS],
                    d::ROUND if scale == 0 => &[OVERFLOW, DIVISION_BY_ZERO],
                    d::DIV | d::ROUND if scale <= 34 => {
                        &[OVERFLOW, DIVISION_BY_ZERO, INEXACT_DIVISION]
                    }
                    _ => return false,
                };
                signature(args, &[Decimal, Decimal]) && self.numeric_result(t, Decimal, errors)
            }
        }
    }

    fn option(self, t: Ty) -> Option<Type> {
        let Value(Choice(i)) = t else { return None };
        let r = &self.module.records[i];
        if r.name.starts_with("Option[") && self.module.variants[&i] == [0, 1, 1] {
            Some(r.fields[0].ty)
        } else {
            None
        }
    }

    fn collection(self, op: Collection, args: &[Expr], t: Ty) -> bool {
        use Collection::*;
        if let Elements(element) = op {
            return matches!(t, Value(array) if array.array_element(&self.module.elements) == Some(element))
                && args.iter().all(|a| a.ty == Value(element));
        }
        let Some((first, rest)) = args.split_first() else {
            return false;
        };
        let Value(src) = first.ty else { return false };
        let elements = &self.module.elements;
        let row = src.row_element(elements);
        let is_array = src.array_element(elements).is_some();
        if matches!(src, OwnedArray(_)) && !matches!(op, Length | Append | TrimLast | PopOwned) {
            return false;
        }
        let writable = is_array || src.buffer();
        let bounds = |ok| self.numeric_result(t, ok, &[crate::records::BOUNDS_TAG]);
        let same_view = |v: Type| {
            row.is_some()
                && v.view()
                && src.byte_storage() == v.byte_storage()
                && v.row_element(elements) == row
                && (src.view() || matches!(first.kind, Kind::Borrow(_)))
        };
        match op {
            Elements(_) => unreachable!(),
            Append => {
                is_array
                    && row.is_some_and(|item| signature(rest, &[item, Int]))
                    && t == Value(Unit)
            }
            PopOwned => matches!(src, OwnedArray(_)) && rest.is_empty() && self.option(t) == row,
            TrimLast => is_array && signature(rest, &[Int]) && t == Value(Unit),
            Allocate { ty, checked } => {
                self.valid(ty)
                    && !ty.view()
                    && src == Int
                    && ty.row_element(elements).is_some_and(|item| {
                        (!ty.buffer() && rest.is_empty())
                            || (!item.exclusive() && signature(rest, &[item]))
                    })
                    && if checked {
                        bounds(ty)
                    } else {
                        t == Value(ty)
                            && matches!(first.kind, Kind::Int(0..=ir::MAX_LENGTH))
                            && (ty != BufferByte || matches!(rest[0].kind, Kind::Int(0..=255)))
                    }
            }
            Freeze => {
                src.buffer()
                    && !src.byte_storage()
                    && rest.is_empty()
                    && !matches!(first.kind, Kind::Get(_) | Kind::Borrow(_) | Kind::Field(..))
                    && matches!(t, Value(array) if array.array_element(elements) == row)
            }
            Thaw => {
                is_array
                    && rest.is_empty()
                    && matches!(t, Value(buf) if buf.buffer() && !buf.byte_storage() && buf.row_element(elements) == row)
            }
            View => {
                rest.is_empty()
                    && match (src, t) {
                        (Text, Value(ViewByte | Graphemes | Scalars)) => true,
                        (_, Value(v)) => same_view(v),
                        _ => false,
                    }
            }
            Slice => {
                signature(rest, &[Int, Int])
                    && matches!(t, Value(Outcome(i))
                if same_view(self.module.outcomes[i].success) && bounds(self.module.outcomes[i].success))
            }
            Length => rest.is_empty() && row.is_some() && t == Value(Int),
            Read => {
                signature(rest, &[Int])
                    && row.is_some()
                    && self.option(t) == row
                    && (!is_array
                        || !matches!(first.kind, Kind::Borrow(_))
                        || rest[0].simple_operand())
            }
            Write => {
                writable && row.is_some_and(|item| signature(rest, &[Int, item])) && bounds(Unit)
            }
            Fill => {
                writable
                    && !src.byte_storage()
                    && row.is_some_and(|item| signature(rest, &[item]))
                    && t == Value(Unit)
            }
            Words => src == Text && rest.is_empty() && t == Value(ArrayText),
            Count => matches!(src, Scalars | Graphemes) && rest.is_empty() && t == Value(Int),
            KeyHash => src.map_key() && rest.is_empty() && t == Value(Int),
            KeyEqual => src.map_key() && signature(rest, &[src]) && t == Value(Bool),
        }
    }
}
