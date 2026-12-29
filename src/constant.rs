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
    Bool(bool),
    Text(Arc<str>),
    Array(Arc<[i64]>),
    Unit,
}

pub(crate) type Constants = BTreeMap<String, (Span, Constant)>;

impl Constant {
    pub(crate) fn literal(&self, span: Span) -> ir::Expr {
        use ir::Kind as K;
        let (ty, kind) = match self {
            Self::Int(n) => (Type::Int, K::Int(*n)),
            Self::Bool(b) => (Type::Bool, K::Bool(*b)),
            Self::Text(t) => (Type::Text, K::Text(t.to_string())),
            Self::Array(a) => (Type::ArrayInt, K::Array(a.to_vec())),
            Self::Unit => (Type::Unit, K::Unit),
        };
        ir::Expr::new(span, Ty::Value(ty), kind)
    }

    pub(crate) fn contract(&self) -> (&'static str, String) {
        match self {
            Self::Int(n) => ("Int", n.to_string()),
            Self::Bool(b) => ("Bool", b.to_string()),
            Self::Text(t) => ("String", format!("{t:?}")),
            Self::Array(a) => ("Array[Int]", format!("{a:?}")),
            Self::Unit => ("Unit", "()".into()),
        }
    }
}

pub(crate) fn evaluate(
    expr: &Expr,
    resolve: &impl Fn(&Name) -> Option<Constant>,
) -> Result<Constant> {
    use Constant::*;
    let span = expr.span;
    Ok(match &expr.kind {
        Kind::Int(n) => Int(*n),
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
