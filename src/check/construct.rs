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
        template: usize,
        sig: &Signature,
        source: &ast::Expr,
        hint: Option<Type>,
    ) -> Result<Expr> {
        let ast::Kind::Call {
            name,
            args,
            type_args,
            ..
        } = &source.kind
        else {
            unreachable!()
        };
        let site = source.span;
        let module = self.types.source;
        let record = &module.records[template];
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
        let layout = if self.types.record_template(&name.text).is_none() {
            if !type_args.is_empty() {
                return Err(site.issue(Code::ARITY, "this call accepts no type arguments"));
            }
            Some(match self.types.named(&name.text) {
                Some(Record(id)) => id,
                _ => template,
            })
        } else if !type_args.is_empty() {
            let args = type_args
                .iter()
                .map(|t| self.types.signature_type(t, &self.substitutions))
                .collect::<Result<Vec<_>>>()?;
            Some(self.types.apply_record(template, args, name.span)?)
        } else {
            match hint {
                Some(Record(i))
                    if self
                        .types
                        .record_args
                        .get(&i)
                        .is_some_and(|(n, _)| *n == template) =>
                {
                    Some(i)
                }
                _ => None,
            }
        };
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
            if !matches && let Some(value) = self.types.defaults.get(&(template, i)) {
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
        let mut sub = HashMap::new();
        for (i, (field, item)) in fields.iter().zip(plan).enumerate() {
            // Resolve fields in evaluation order. A supplied value can bind
            // a parameter once, then provide context for later literals.
            let value = match item {
                Input::Supplied(arg)
                    if layout.is_none()
                        && generics::needs_inference(&field.ty, &record.generics, &sub) =>
                {
                    let value = self.value(&arg.value)?;
                    let Value(t) = value.ty else {
                        return Err(arg.value.span.issue(Code::TYPE, "field requires a value"));
                    };
                    self.infer_arguments(&record.generics, &field.ty, t, &mut sub, arg.value.span)?;
                    let ty = self.types.substitute(&field.ty, &sub)?;
                    if t != ty {
                        return Err(self
                            .mismatch(arg.value.span, ty, value.ty)
                            .note(field.name.span, "field declared here"));
                    }
                    value
                }
                Input::Supplied(arg) => {
                    let ty = match layout {
                        Some(id) => self.types.records[id].fields[i].ty,
                        None => self.types.substitute(&field.ty, &sub)?,
                    };
                    self.expect(&arg.value, ty).map_err(|e| {
                        if e.code == Code::TYPE && e.related.is_none() {
                            e.note(field.name.span, "field declared here")
                        } else {
                            e
                        }
                    })?
                }
                Input::Default(default) => {
                    let mut expr = default.literal(name.span);
                    expr.ty = Value(self.types.records[template].fields[i].ty);
                    expr
                }
            };
            values.push(value);
        }
        let id = if let Some(id) = layout {
            id
        } else {
            let args = record.generics.iter().map(|v| {
                sub.get(&v.text).copied().ok_or_else(||name.span.issue(
                    Code::TYPE,format!("cannot infer '{}' for '{}', supply type arguments or a typed context",v.text,name.text)))
            }).collect::<Result<_>>()?;
            self.types.apply_record(template, args, name.span)?
        };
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
