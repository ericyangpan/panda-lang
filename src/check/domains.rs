//! Domain identities are checked before erasure. Validation is a normal
//! conditional producing Result, so input evaluation and drops stay visible.
use super::*;
use crate::records::Domain;

pub(super) fn validators(types: &Types, signatures: &Signatures) -> Result<()> {
    for d in &types.domains {
        let Some(predicate) = &d.validator else {
            continue;
        };
        let Some(sig) = signatures.get(&predicate.text) else {
            return Err(predicate
                .span
                .issue(Code::UNKNOWN, "unknown validation predicate"));
        };
        let ordinary = matches!(sig.target,Target::Function(i) if types.source.functions[i].generics.is_empty());
        if !ordinary
            || sig.params != [(d.base, Access::Value)]
            || sig
                .rules
                .first()
                .is_some_and(|r| r.required || r.default.is_some())
            || sig.result != Bool
            || !sig.effects.is_empty()
            || !predicate.text.ends_with('?')
        {
            return Err(predicate.span.issue(
                Code::TYPE,
                format!(
                    "validator must be a pure, infallible predicate with one ordinary {} parameter and no default",
                    types.label(d.base)
                ),
            ));
        }
    }
    Ok(())
}

fn call(at: Span, result: Type, target: Target, args: Vec<Expr>) -> Expr {
    Expr::new(
        at,
        Value(result),
        Kind::Call {
            target,
            args,
            writes: vec![],
        },
    )
}

fn cast(value: Expr, ty: Type) -> Expr {
    if value.ty == Value(ty) {
        value
    } else {
        call(value.span, ty, Target::Retype, vec![value])
    }
}

fn interval(d: &Domain) -> Option<(i64, i64)> {
    if d.nominal { None } else { d.bounds }
}

#[derive(Clone, Copy)]
struct Bounds {
    lo: i64,
    hi: i64,
    derived: bool,
}

impl Bounds {
    fn within(self, range: (i64, i64)) -> bool {
        self.lo >= range.0 && self.hi <= range.1
    }

    fn combine(self, op: Op, rhs: Self) -> Option<(i64, i64)> {
        if !self.derived && !rhs.derived {
            return None;
        }
        let [a, b, c, d] = [self.lo, self.hi, rhs.lo, rhs.hi].map(i128::from);
        let (lo, hi) = match op {
            Op::Add => (a + c, b + d),
            Op::Sub => (a - d, b - c),
            Op::Mul => {
                let all = [a * c, a * d, b * c, b * d];
                (*all.iter().min()?, *all.iter().max()?)
            }
            _ => return None,
        };
        Some((lo.try_into().ok()?, hi.try_into().ok()?))
    }
}

impl Checker<'_, '_> {
    fn bounds(&self, source: &ast::Expr, value: &Expr) -> Option<Bounds> {
        let (lo, hi, derived) = match value.ty {
            Value(Int) => match (&value.kind, &source.kind) {
                (
                    Kind::Call {
                        target: Target::Proven { lower, upper, .. },
                        ..
                    },
                    _,
                ) => (*lower, *upper, true),
                (_, ast::Kind::Int(n) | ast::Kind::IntLimit(n)) => (*n, *n, false),
                _ => (i64::MIN, i64::MAX, false),
            },
            Value(ty) => {
                let (a, b) = interval(self.types.domain(ty)?)?;
                (a, b, true)
            }
            Never => return None,
        };
        Some(Bounds { lo, hi, derived })
    }

    pub(super) fn base_value(&self, value: Expr) -> Expr {
        if let Value(ty) = value.ty
            && let Some(d) = self.types.domain(ty)
            && !d.nominal
        {
            cast(value, d.base)
        } else {
            value
        }
    }

    fn domain_witness(&self, source: &ast::Expr, value: &Expr, d: &Domain) -> Result<bool> {
        let Some(required) = d.bounds else {
            return Ok(d.validator.is_none());
        };
        let Some(fact) = self.bounds(source, value) else {
            return Ok(false);
        };
        if fact.within(required) {
            return Ok(true);
        }
        if matches!(source.kind, ast::Kind::Int(_) | ast::Kind::IntLimit(_)) {
            return Err(source
                .span
                .issue(
                    Code::LITERAL,
                    format!(
                        "{} is outside {}[{}..={}]",
                        fact.lo, d.name, required.0, required.1
                    ),
                )
                .with(
                    json!({"required":{"lower":required.0,"upper":required.1},"actual":fact.lo}),
                ));
        }
        Ok(false)
    }

    pub(super) fn compatible(
        &mut self,
        source: &ast::Expr,
        value: Expr,
        expected: Type,
    ) -> Result<Expr> {
        let Value(actual) = value.ty else {
            return Ok(value);
        };
        if actual == expected {
            return Ok(value);
        }
        if let Some(domain) = self.types.domain(expected)
            && !domain.nominal
            && let Some((min, max)) = domain.bounds
            && let Some(bounds) = self.bounds(source, &value)
        {
            if self.domain_witness(source, &value, domain)? {
                return Ok(cast(value, expected));
            }
            if bounds.derived {
                return Err(source.span.issue(Code::TYPE,format!(
                    "cannot prove {}..={} lies in {}..={} for {}, validate explicitly",
                    bounds.lo,bounds.hi,min,max,domain.name
                )).with(json!({"required":{"lower":min,"upper":max},"derived":{"lower":bounds.lo,"upper":bounds.hi}})));
            }
        }
        if let Some(d) = self.types.domain(actual)
            && !d.nominal
        {
            if expected == d.base {
                return Ok(cast(value, d.base));
            }
            if expected == Float
                && let Some((lo, hi)) = d.bounds
            {
                let exact = (lo >= -(1i64 << 53) && hi <= 1i64 << 53)
                    || (lo == hi && crate::numbers::exact_float(lo).is_ok());
                if exact {
                    return Ok(call(
                        source.span,
                        Float,
                        Target::Numeric(ir::Numeric::IntToFloat { round: true }),
                        vec![cast(value, Int)],
                    ));
                }
            }
        }
        if expected == Decimal
            && (actual == Int
                || self
                    .types
                    .domain(actual)
                    .is_some_and(|d| !d.nominal && d.base == Int))
        {
            return self.decimal_operand(cast(value, Int));
        }
        Ok(value)
    }

    pub(super) fn construct_domain(
        &mut self,
        name: &Name,
        ty: Type,
        args: &[ast::Argument],
    ) -> Result<Expr> {
        let [arg] = args else {
            return Err(name
                .span
                .issue(Code::ARITY, "a single-value constructor takes one argument"));
        };
        check_ordinary_label(0, arg, "value")?;
        self.argument_access(arg, Access::Value, 0)?;
        let d = self.types.domain(ty).unwrap().clone();
        let value = self.value(&arg.value)?;
        let source = &arg.value;
        let at = name.span;
        let actual = match value.ty {
            Value(t) => t,
            _ => return Err(self.mismatch(source.span, d.base, value.ty)),
        };
        if actual == ty {
            return Ok(value);
        }
        let valid = self.domain_witness(source, &value, &d)?;
        let value = self.base_value(value);
        if value.ty != Value(d.base) {
            return Err(self.mismatch(source.span, d.base, value.ty));
        }
        if valid {
            return Ok(cast(value, ty));
        }
        let id = d.invalid.unwrap();
        let set = self.types.intern_errors(vec![id]);
        let result = self.types.outcome(ty, set);
        let slot = self.temporary(d.base, at)?;
        let assign = Expr::new(at, Value(Unit), Kind::Set(slot, Box::new(value)));
        let load = || Expr::new(at, Value(d.base), Kind::Get(slot));
        let test = if let Some((lo, hi)) = d.bounds {
            let compare = |op, n| {
                Expr::new(
                    at,
                    Value(Bool),
                    Kind::Binary(
                        op,
                        Box::new(load()),
                        Box::new(Expr::new(at, Value(Int), Kind::Int(n))),
                    ),
                )
            };
            Expr::new(
                at,
                Value(Bool),
                Kind::If {
                    condition: Box::new(compare(Op::GreaterEqual, lo)),
                    then: vec![compare(Op::LessEqual, hi)],
                    otherwise: vec![Expr::new(at, Value(Bool), Kind::Bool(false))],
                },
            )
        } else {
            let predicate = d.validator.as_ref().unwrap();
            let sig = &self.signatures[&predicate.text];
            call(at, Bool, sig.target, vec![load()])
        };
        let tag = self.types.enums[id].variants[0].1;
        let failure = Expr::new(at, Value(Enum(id)), Kind::Tag(tag));
        let branch = Expr::new(
            at,
            Value(result),
            Kind::If {
                condition: Box::new(test),
                then: vec![call(at, result, Target::Success, vec![cast(load(), ty)])],
                otherwise: vec![call(at, result, Target::Failure(ty), vec![failure])],
            },
        );
        Ok(Expr::new(
            at,
            Value(result),
            Kind::Sequence(vec![assign, branch]),
        ))
    }

    pub(super) fn proven(
        &self,
        op: Op,
        a: &ast::Expr,
        b: &ast::Expr,
        left: &Expr,
        right: &Expr,
    ) -> Option<Target> {
        let (lower, upper) = self.bounds(a, left)?.combine(op, self.bounds(b, right)?)?;
        Some(Target::Proven { op, lower, upper })
    }

    pub(super) fn equality(&self, left: Expr, right: Expr) -> (Expr, Expr) {
        if let Value(ty) = left.ty
            && right.ty == left.ty
            && let Some(d) = self.types.domain(ty)
        {
            return (cast(left, d.base), cast(right, d.base));
        }
        (left, right)
    }
}
