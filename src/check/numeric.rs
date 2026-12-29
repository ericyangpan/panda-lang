//! Numeric constructors are explicit conversions. Rounding is part of each
//! call and never a property of the surrounding scope.
use super::*;
use crate::numbers::{NONFINITE, OVERFLOW, PRECISION_LOSS};

fn rounding(args: &[ast::Argument], at: Span) -> Result<bool> {
    match args {
        [] => Ok(false),
        [arg]
            if arg.marker.is_none()
                && !arg.range_end
                && arg.label.as_ref().is_some_and(|n| n.text == "rounding")
                && matches!(&arg.value.kind,ast::Kind::Name(n) if n.text=="HalfEven") =>
        {
            Ok(true)
        }
        _ => Err(at.issue(Code::TYPE, "expected 'rounding: HalfEven'")),
    }
}

impl Checker<'_, '_> {
    pub(super) fn numeric_hint<'s>(
        &self,
        arms: impl IntoIterator<Item = &'s ast::Block>,
    ) -> Option<Type> {
        let known = BTreeMap::new();
        arms.into_iter()
            .filter_map(|b| b.last())
            .filter_map(|v| self.operand_type(v, &known))
            .find(|&ty| matches!(ty, Float | Decimal))
    }

    fn numeric_call(
        &mut self,
        span: Span,
        op: ir::Numeric,
        args: Vec<Expr>,
        success: Type,
        failures: &[i32],
    ) -> Result<Expr> {
        let result = if failures.is_empty() {
            success
        } else {
            self.types.numeric_result(success, failures)
        };
        Ok(Expr::new(
            span,
            Value(result),
            Kind::Call {
                target: Target::Numeric(op),
                args,
                writes: vec![],
            },
        ))
    }

    pub(super) fn conversion(&mut self, name: &Name, args: &[ast::Argument]) -> Result<Expr> {
        use ir::Numeric::*;
        let at = name.span;
        let [input, rest @ ..] = args else {
            return Err(at.issue(Code::ARITY, "conversion requires a value"));
        };
        if input.label.is_some() || input.marker.is_some() || input.range_end {
            return Err(at.issue(Code::TYPE, "conversion requires an unlabeled value"));
        }
        let round = rounding(rest, at)?;
        let value = self.value(&input.value)?;
        let (op, success, errors): (ir::Numeric, _, &[i32]) = match (name.text.as_str(), value.ty) {
            ("Decimal", Value(Int)) if !round => (IntToDecimal, Decimal, &[]),
            ("Decimal", Value(Float)) => (
                FloatToDecimal { round },
                Decimal,
                if round {
                    &[NONFINITE, OVERFLOW]
                } else {
                    &[OVERFLOW, PRECISION_LOSS, NONFINITE]
                },
            ),
            ("Int", Value(Decimal)) => (
                DecimalToInt { round },
                Int,
                if round {
                    &[OVERFLOW]
                } else {
                    &[OVERFLOW, PRECISION_LOSS]
                },
            ),
            ("Float", Value(Decimal)) => (
                DecimalToFloat { round },
                Float,
                if round { &[] } else { &[PRECISION_LOSS] },
            ),
            ("Float", Value(Int)) => (
                IntToFloat { round },
                Float,
                if round { &[] } else { &[PRECISION_LOSS] },
            ),
            ("Int", Value(Float)) => (
                FloatToInt { round },
                Int,
                if round {
                    &[OVERFLOW, NONFINITE]
                } else {
                    &[OVERFLOW, NONFINITE, PRECISION_LOSS]
                },
            ),
            _ => {
                return Err(at.issue(
                    Code::TYPE,
                    format!(
                        "unsupported conversion from {} to {}",
                        self.types.describe(value.ty),
                        name.text
                    ),
                ));
            }
        };
        self.numeric_call(at, op, vec![value], success, errors)
    }
}

impl Checker<'_, '_> {
    pub(super) fn decimal_operand(&mut self, value: Expr) -> Result<Expr> {
        match value.ty {
            Value(Decimal) => Ok(value),
            Value(Int) => self.numeric_call(
                value.span,
                ir::Numeric::IntToDecimal,
                vec![value],
                Decimal,
                &[],
            ),
            _ => Err(self.mismatch(value.span, Decimal, value.ty)),
        }
    }

    pub(super) fn decimal_binary(
        &mut self,
        span: Span,
        op: Op,
        left: Expr,
        right: Expr,
    ) -> Result<Expr> {
        use crate::{
            decimal as d,
            numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION},
        };
        use ir::Numeric::*;
        let args = vec![self.decimal_operand(left)?, self.decimal_operand(right)?];
        let operation = match op {
            Op::Add => d::ADD,
            Op::Sub => d::SUB,
            Op::Mul => d::MUL,
            Op::Div => d::DIV,
            Op::Mod | Op::Floor => {
                return Err(
                    span.issue(Code::TYPE, "floor division and modulo require Int operands")
                );
            }
            _ => return self.numeric_call(span, DecimalCompare(op), args, Bool, &[]),
        };
        let errors: &[i32] = if op == Op::Div {
            &[OVERFLOW, DIVISION_BY_ZERO, INEXACT_DIVISION]
        } else {
            &[OVERFLOW, PRECISION_LOSS]
        };
        self.numeric_call(
            span,
            DecimalArithmetic {
                operation,
                scale: 0,
            },
            args,
            Decimal,
            errors,
        )
    }

    pub(super) fn divide(
        &mut self,
        span: Span,
        numerator: Expr,
        args: &[ast::Argument],
    ) -> Result<Expr> {
        use crate::numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION};
        let [rhs, places, policy] = args else {
            return Err(span.issue(
                Code::ARITY,
                "expected divide(value, scale: places, rounding: HalfEven)",
            ));
        };
        if rhs.label.is_some() || rhs.marker.is_some() || rhs.range_end {
            return Err(rhs
                .value
                .span
                .issue(Code::TYPE, "expected an unlabeled divisor"));
        }
        let rhs = self.expect(&rhs.value, Decimal)?;
        let scale = match (&places.label, &places.value.kind) {
            (Some(label), ast::Kind::Int(n @ 0..=34))
                if label.text == "scale" && places.marker.is_none() && !places.range_end =>
            {
                *n as u32
            }
            _ => {
                return Err(places.value.span.issue(
                    Code::TYPE,
                    "scale requires an integer literal from 0 through 34",
                ));
            }
        };
        rounding(std::slice::from_ref(policy), policy.value.span)?;
        let errors: &[i32] = if scale == 0 {
            &[OVERFLOW, DIVISION_BY_ZERO]
        } else {
            &[OVERFLOW, DIVISION_BY_ZERO, INEXACT_DIVISION]
        };
        self.numeric_call(
            span,
            ir::Numeric::DecimalArithmetic {
                operation: crate::decimal::ROUND,
                scale,
            },
            vec![numerator, rhs],
            Decimal,
            errors,
        )
    }
}
