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
            .find(|&ty| ty == Float)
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
