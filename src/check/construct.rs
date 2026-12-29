//! Record construction validates the whole label sequence before evaluating
//! any argument. Omissions insert already checked constants in field order.
use super::*;

enum Input<'a> {
    Supplied(&'a ast::Argument),
    Default(crate::constant::Constant),
}

impl Checker<'_, '_> {
    pub(super) fn construct(
        &mut self,
        id: usize,
        sig: &Signature,
        site: Span,
        name: &Name,
        args: &[ast::Argument],
    ) -> Result<Expr> {
        let module = self.types.source;
        let record = &module.records[id];
        let boundary = module.boundary(name.span, record.name.span);
        if record.init < boundary {
            return Err(name
                .span
                .issue(
                    Code::PRIVATE,
                    format!("constructor '{}' is private", name.text),
                )
                .note(record.name.span, "construction restricted here"));
        }
        let fields = &record.fields;
        for arg in args {
            if let Some(label) = &arg.label
                && let Some(field) = fields.iter().find(|f| f.name.text == label.text)
                && field.visibility < boundary
            {
                return Err(label
                    .span
                    .issue(Code::PRIVATE, format!("field '{}' is private", label.text))
                    .note(field.name.span, "field declared here"));
            }
        }
        let min = fields.iter().filter(|f| f.default.is_none()).count();
        let max = fields.iter().filter(|f| f.visibility >= boundary).count();
        if !(min..=max).contains(&args.len()) {
            let expected = if min == max {
                min.to_string()
            } else {
                format!("{min} to {max}")
            };
            return Err(name
                .span
                .issue(
                    Code::ARITY,
                    format!(
                        "'{}' expects {expected} argument(s), found {}",
                        name.text,
                        args.len()
                    ),
                )
                .with(json!({"expected":min,"maximum":max,"actual":args.len()}))
                .note(record.name.span, "record declared here"));
        }

        let mut cursor = 0;
        let mut plan = Vec::with_capacity(fields.len());
        for (i, field) in fields.iter().enumerate() {
            let arg = args.get(cursor);
            let matches = arg
                .and_then(|a| a.label.as_ref())
                .is_some_and(|n| n.text == field.name.text);
            if !matches && let Some(value) = self.types.defaults.get(&field.name.span.start) {
                plan.push(Input::Default(value.clone()));
                continue;
            }
            let Some(arg) = arg else {
                return Err(name
                    .span
                    .issue(Code::LABEL, format!("missing field '{}:'", field.name.text))
                    .note(field.name.span, "required field declared here"));
            };
            sig.check_label(i, cursor, arg)?;
            self.argument_access(arg, Access::Value, cursor)?;
            cursor += 1;
            plan.push(Input::Supplied(arg));
        }
        if let Some(arg) = args.get(cursor) {
            let at = arg.label.as_ref().map_or(arg.value.span, |l| l.span);
            return Err(at
                .issue(
                    Code::LABEL,
                    "expected an explicit field label in declaration order",
                )
                .note(record.name.span, "record declared here"));
        }
        let mut values = Vec::with_capacity(plan.len());
        for (field, item) in fields.iter().zip(plan) {
            let value = match item {
                Input::Supplied(arg) => self
                    .expect(&arg.value, sig.params[values.len()].0)
                    .map_err(|e| {
                        if e.code == Code::TYPE && e.related.is_none() {
                            e.note(field.name.span, "field declared here")
                        } else {
                            e
                        }
                    })?,
                Input::Default(default) => {
                    let mut expr = default.literal(name.span);
                    expr.ty = Value(sig.params[values.len()].0);
                    expr
                }
            };
            values.push(value);
        }
        Ok(Expr::new(
            site,
            Value(Record(id)),
            Kind::Call {
                target: Target::Constructor,
                args: values,
                writes: vec![],
            },
        ))
    }
}
