//! Constant expressions have no calls, mutable inputs or target-specific operations.
//! Resolve the dependency graph iteratively before evaluating any function.
use crate::{
    Code, Span,
    ast::{self, Expr, Kind, Name, Op},
    diagnostic::Result,
    ir::{self, Ty, Type},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Constant {
    Int(i64),
    Float(u64),
    Decimal(u128),
    Bool(bool),
    Text(Arc<str>),
    Array(Arc<[i64]>),
    Unit,
}

pub(crate) type Constants = BTreeMap<String, (Span, Constant)>;

impl Constant {
    pub(crate) fn ty(&self) -> Type {
        match self {
            Self::Int(_) => Type::Int,
            Self::Float(_) => Type::Float,
            Self::Decimal(_) => Type::Decimal,
            Self::Bool(_) => Type::Bool,
            Self::Text(_) => Type::Text,
            Self::Array(_) => Type::ArrayInt,
            Self::Unit => Type::Unit,
        }
    }

    /// Normalize the exact implicit conversions before comparing or publishing defaults.
    pub(crate) fn for_default(self, expr: &Expr, ty: Type) -> Result<Self> {
        match (self, ty) {
            (Self::Int(n), Type::Float) if matches!(expr.kind, Kind::Int(_)) => {
                let value = crate::numbers::exact_float(n).map_err(|_| {
                    expr.span.issue(
                        Code::LITERAL,
                        "integer literal cannot be represented exactly as Float",
                    )
                })?;
                Ok(Self::Float(value.to_bits()))
            }
            (Self::Int(n), Type::Decimal) => {
                Ok(Self::Decimal(crate::decimal::Decimal::from_int(n).0))
            }
            (v, _) => Ok(v),
        }
    }

    pub(crate) fn syntax(&self, span: Span) -> Expr {
        let kind = match self {
            Self::Int(n) => Kind::Int(*n),
            Self::Float(n) => Kind::Float(*n),
            Self::Decimal(n) => Kind::Decimal(*n),
            Self::Bool(b) => Kind::Bool(*b),
            Self::Text(s) => Kind::Text(s.to_string()),
            Self::Array(a) => Kind::Array(a.to_vec()),
            Self::Unit => Kind::Unit,
        };
        Expr { span, kind }
    }

    pub(crate) fn literal(&self, span: Span) -> ir::Expr {
        use ir::Kind as K;
        let kind = match self {
            Self::Int(n) => K::Int(*n),
            Self::Float(n) => K::Float(*n),
            Self::Decimal(n) => K::Decimal(*n),
            Self::Bool(b) => K::Bool(*b),
            Self::Text(t) => K::Text(t.to_string()),
            Self::Array(a) => K::Array(a.to_vec()),
            Self::Unit => K::Unit,
        };
        ir::Expr::new(span, Ty::Value(self.ty()), kind)
    }

    pub(crate) fn contract(&self) -> (&'static str, String) {
        match self {
            Self::Int(n) => ("Int", n.to_string()),
            Self::Float(n) => ("Float", format!("{:?}", f64::from_bits(*n))),
            Self::Decimal(n) => ("Decimal", format!("{}d", crate::decimal::Decimal(*n))),
            Self::Bool(b) => ("Bool", b.to_string()),
            Self::Text(t) => ("String", format!("{t:?}")),
            Self::Array(a) => ("Array[Int]", format!("{a:?}")),
            Self::Unit => ("Unit", "()".into()),
        }
    }
}

pub(crate) fn resolved(expr: &Expr, constants: &Constants) -> Result<Constant> {
    evaluate(expr, &|n| constants.get(&n.text).map(|(_, c)| c.clone()))
}

pub(crate) fn evaluate(
    expr: &Expr,
    resolve: &impl Fn(&Name) -> Option<Constant>,
) -> Result<Constant> {
    use Constant::*;
    let span = expr.span;
    Ok(match &expr.kind {
        Kind::Int(n) | Kind::IntLimit(n) => Int(*n),
        Kind::Float(n) => Float(*n),
        Kind::Decimal(n) => Decimal(*n),
        Kind::Bool(b) => Bool(*b),
        Kind::Text(t) => Text(t.as_str().into()),
        Kind::Array(a) => Array(a.as_slice().into()),
        Kind::Unit => Unit,
        Kind::Name(n) => resolve(n).ok_or_else(|| {
            n.span.issue(
                Code::CONSTANT,
                format!("'{}' is not a compile-time constant", n.text),
            )
        })?,
        Kind::Binary { op, left, right } => {
            let a = evaluate(left, resolve)?;
            let b = evaluate(right, resolve)?;
            if matches!(a, Decimal(_)) || matches!(b, Decimal(_)) {
                use crate::decimal as d;
                let decimal =
                    |value| match value {
                        Decimal(bits) => Ok(d::Decimal(bits)),
                        Int(num) => Ok(d::Decimal::from_int(num)),
                        _ => Err(span
                            .issue(Code::TYPE, "expected Decimal or Int in constant expression")),
                    };
                let (a, b) = (decimal(a)?, decimal(b)?);
                let operation = match op {
                    Op::Add => d::ADD,
                    Op::Sub => d::SUB,
                    Op::Mul => d::MUL,
                    Op::Div => d::DIV,
                    Op::Equal => return Ok(Bool(a == b)),
                    Op::Less => return Ok(Bool(a.compare(b).is_lt())),
                    Op::LessEqual => return Ok(Bool(a.compare(b).is_le())),
                    Op::Greater => return Ok(Bool(a.compare(b).is_gt())),
                    Op::GreaterEqual => return Ok(Bool(a.compare(b).is_ge())),
                    _ => {
                        return Err(span
                            .issue(Code::TYPE, "floor division and modulo require Int operands"));
                    }
                };
                return a
                    .arithmetic(b, operation, 0)
                    .map(|d| Decimal(d.0))
                    .map_err(|tag| {
                        span.issue(
                            Code::CONSTANT,
                            match tag {
                                crate::numbers::OVERFLOW => {
                                    "decimal overflow in constant expression"
                                }
                                crate::numbers::DIVISION_BY_ZERO => {
                                    "division by zero in constant expression"
                                }
                                crate::numbers::INEXACT_DIVISION => {
                                    "inexact division in constant expression"
                                }
                                _ => "decimal precision loss in constant expression",
                            },
                        )
                    });
            }
            if matches!(a, Float(_)) || matches!(b, Float(_)) {
                let as_float = |source: &Expr, v: Constant| match v {
                    Float(bits) => Ok(f64::from_bits(bits)),
                    Int(n) if matches!(source.kind, Kind::Int(_)) => crate::numbers::exact_float(n)
                        .map_err(|_| {
                            source.span.issue(
                                Code::LITERAL,
                                "integer literal cannot be represented exactly as Float",
                            )
                        }),
                    _ => Err(source
                        .span
                        .issue(Code::TYPE, "expected Float in constant expression")),
                };
                let a = if *op == Op::Sub && left.span == span {
                    -0.0
                } else {
                    as_float(left, a)?
                };
                let b = as_float(right, b)?;
                return Ok(match op {
                    Op::Add => Float((a + b).to_bits()),
                    Op::Sub => Float((a - b).to_bits()),
                    Op::Mul => Float((a * b).to_bits()),
                    Op::Div => Float((a / b).to_bits()),
                    Op::Less => Bool(a < b),
                    Op::LessEqual => Bool(a <= b),
                    Op::Greater => Bool(a > b),
                    Op::GreaterEqual => Bool(a >= b),
                    Op::Equal => Bool(a == b),
                    _ => {
                        return Err(span
                            .issue(Code::TYPE, "floor division and modulo require Int operands"));
                    }
                });
            }
            let checked = |v: Option<i64>| {
                v.map(Int).ok_or_else(|| {
                    span.issue(Code::CONSTANT, "integer overflow in constant expression")
                })
            };
            match (op, a, b) {
                (Op::Add, Int(a), Int(b)) => checked(a.checked_add(b))?,
                (Op::Sub, Int(a), Int(b)) => checked(a.checked_sub(b))?,
                (Op::Mul, Int(a), Int(b)) => checked(a.checked_mul(b))?,
                (Op::Div | Op::Floor | Op::Mod, Int(a), Int(b)) => {
                    use crate::numbers::*;
                    let result = if *op == Op::Mod {
                        remainder(a, b)
                    } else {
                        quotient(a, b, *op == Op::Floor)
                    };
                    Int(result.map_err(|tag| {
                        span.issue(
                            Code::CONSTANT,
                            match tag {
                                DIVISION_BY_ZERO => "division by zero in constant expression",
                                INEXACT_DIVISION => "inexact division in constant expression",
                                _ => "integer overflow in constant expression",
                            },
                        )
                    })?)
                }
                (Op::Less, Int(a), Int(b)) => Bool(a < b),
                (Op::LessEqual, Int(a), Int(b)) => Bool(a <= b),
                (Op::Greater, Int(a), Int(b)) => Bool(a > b),
                (Op::GreaterEqual, Int(a), Int(b)) => Bool(a >= b),
                (Op::Equal, Int(a), Int(b)) => Bool(a == b),
                (Op::Equal, Bool(a), Bool(b)) => Bool(a == b),
                (Op::Equal, Text(a), Text(b)) => Bool(a == b),
                _ => return Err(span.issue(Code::TYPE, "invalid constant operands")),
            }
        }
        _ => {
            return Err(span.issue(
                Code::CONSTANT,
                "expected a compile-time constant expression",
            ));
        }
    })
}

pub(crate) fn collect(module: &ast::Module) -> Result<Constants> {
    let mut names = BTreeMap::new();
    for (i, (name, _)) in module.constants.iter().enumerate() {
        if let Some(prev) = names.insert(&name.text, i) {
            return Err(name
                .span
                .issue(Code::DUPLICATE, "duplicate constant")
                .note(module.constants[prev].0.span, "first declaration"));
        }
    }
    let mut pending = vec![0usize; names.len()];
    let mut users = vec![vec![]; names.len()];
    let mut ready = VecDeque::new();
    for (i, (_, value)) in module.constants.iter().enumerate() {
        let mut work = vec![value];
        while let Some(expr) = work.pop() {
            match &expr.kind {
                Kind::Name(name) => {
                    if let Some(&j) = names.get(&name.text) {
                        pending[i] += 1;
                        users[j].push(i);
                    }
                }
                Kind::Binary { left, right, .. } => {
                    work.extend([left.as_ref(), right.as_ref()]);
                }
                _ => {}
            }
        }
        if pending[i] == 0 {
            ready.push_back(i);
        }
    }
    let mut values = Constants::new();
    while let Some(i) = ready.pop_front() {
        let (name, expr) = &module.constants[i];
        let value = evaluate(expr, &|n| values.get(&n.text).map(|(_, v)| v.clone()))?;
        values.insert(name.text.clone(), (name.span, value));
        for &j in &users[i] {
            pending[j] -= 1;
            if pending[j] == 0 {
                ready.push_back(j);
            }
        }
    }
    if let Some(i) = pending.iter().position(|count| *count != 0) {
        return Err(module.constants[i]
            .0
            .span
            .issue(Code::CONSTANT, "cyclic constant dependency"));
    }
    Ok(values)
}
