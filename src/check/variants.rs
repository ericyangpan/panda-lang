//! Variant arguments are evaluated once, in source order. A context such as a
//! function parameter supplies type arguments that no payload can identify.
use super::*;

pub(super) fn result_label(variant: &str) -> &'static str {
    if variant == "Ok" { "value" } else { "error" }
}

pub(super) fn label(expected: &str, found: Option<&Name>, at: Span) -> Result<()> {
    let actual = found.map_or("_", |n| n.text.as_str());
    if expected != actual {
        return Err(found
            .map_or(at, |n| n.span)
            .issue(
                Code::LABEL,
                format!("expected payload label '{expected}', found '{actual}'"),
            )
            .with(json!({"expected":expected,"actual":actual})));
    }
    Ok(())
}

impl Checker<'_, '_> {
    pub(super) fn require(
        &mut self,
        site: Span,
        payload: Type,
        receiver: Expr,
        arg: &ast::Argument,
    ) -> Result<Expr> {
        check_ordinary_label(0, arg, "error")?;
        self.argument_access(arg, Access::Value, 0)?;
        let error = self.value(&arg.value)?;
        let set = match error.ty {
            Value(Enum(id)) => self.types.intern_errors(vec![id]),
            Value(Errors(set)) => set,
            _ => {
                return Err(arg
                    .value
                    .span
                    .issue(Code::TYPE, "Option.require expects an error enum value"));
            }
        };
        let result = self.types.outcome(payload, set);
        Ok(Expr::new(
            site,
            Value(result),
            Kind::Call {
                target: Target::Require,
                args: vec![receiver, error],
                writes: vec![],
            },
        ))
    }

    fn completed(
        &mut self,
        name: &Name,
        args: &[ast::Argument],
        hint: Option<Type>,
    ) -> Result<Expr> {
        let Some(Outcome(id)) = hint else {
            return Err(name.span.issue(
                Code::TYPE,
                format!("'{}' requires a Result type from its context", name.text),
            ));
        };
        let [arg] = args else {
            return Err(name
                .span
                .issue(Code::ARITY, "a Result variant requires one payload"));
        };
        check_ordinary_label(0, arg, result_label(&name.text))?;
        self.argument_access(arg, Access::Value, 0)?;
        let outcome = &self.types.outcomes[id];
        let success = outcome.success;
        let (target, value) = if name.text == "Ok" {
            (Target::Success, self.expect(&arg.value, success)?)
        } else {
            let set = outcome.errors;
            let error = self.value(&arg.value)?;
            if !self.accepts_error(set, error.ty) {
                return Err(arg.value.span.issue(
                    Code::TYPE,
                    format!(
                        "expected {}, found {}",
                        self.types.describe(Value(Errors(set))),
                        self.types.describe(error.ty)
                    ),
                ));
            }
            (Target::Failure(success), error)
        };
        Ok(Expr::new(
            name.span,
            Value(Outcome(id)),
            Kind::Call {
                target,
                args: vec![value],
                writes: vec![],
            },
        ))
    }

    fn accepts_error(&self, set: usize, actual: Ty) -> bool {
        let allowed = &self.types.error_sets[set];
        match actual {
            Value(Enum(id)) => allowed.contains(&id),
            Value(Errors(id)) => self.types.error_sets[id]
                .iter()
                .all(|e| allowed.contains(e)),
            _ => false,
        }
    }

    pub(super) fn infer_arguments(
        &self,
        vars: &[Name],
        param: &ast::Type,
        actual: Type,
        sub: &mut HashMap<String, Type>,
        at: Span,
    ) -> Result<()> {
        match param {
            ast::Type::Named(n) if vars.iter().any(|v| v.text == n.text) => {
                if let Some(first) = sub.insert(n.text.clone(), actual)
                    && first != actual
                {
                    return Err(self.mismatch(at, first, Value(actual)));
                }
            }
            ast::Type::Result(_, success, _) => {
                if let Outcome(id) = actual {
                    self.infer_arguments(vars, success, self.types.outcomes[id].success, sub, at)?;
                }
            }
            ast::Type::Applied(n, args) => {
                let row = match n.text.as_str() {
                    "Array" => actual.array_element(&self.types.elements),
                    "Buffer" if actual.buffer() && !actual.byte_storage() => {
                        actual.row_element(&self.types.elements)
                    }
                    "View" if actual.view() && !actual.byte_storage() => {
                        actual.row_element(&self.types.elements)
                    }
                    _ => None,
                };
                if let [param] = args.as_slice()
                    && let Some(element) = row
                {
                    self.infer_arguments(vars, param, element, sub, at)?;
                } else if n.text == "Map"
                    && let [key, value] = args.as_slice()
                    && let Record(id) = actual
                    && let Some(&(k, v, _)) = self.types.maps.get(&id)
                {
                    self.infer_arguments(vars, key, k, sub, at)?;
                    self.infer_arguments(vars, value, v, sub, at)?;
                } else if let Record(id) = actual
                    && let Some((_, concrete)) = self.types.record_args.get(&id)
                    && self.types.record_decl(id).name.text == n.text
                {
                    for (p, t) in args.iter().zip(concrete) {
                        self.infer_arguments(vars, p, *t, sub, at)?;
                    }
                } else if let Choice(id) = actual {
                    let c = &self.types.choices[&id];
                    if self.types.templates[c.template].name.text == n.text {
                        for (p, t) in args.iter().zip(&c.args) {
                            self.infer_arguments(vars, p, *t, sub, at)?;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn variant(
        &mut self,
        name: &Name,
        call: Option<&[ast::Argument]>,
        hint: Option<Type>,
    ) -> Result<Expr> {
        let args = call.unwrap_or_default();
        if matches!(name.text.as_str(), "Ok" | "Err") {
            return self.completed(name, args, hint);
        }
        let (template, tag) = self.types.constructors[&name.text];
        let decl = &self.types.templates[template];
        let params = &decl.payloads[tag];
        if args.len() != params.len() || (call.is_some() && args.is_empty()) {
            let message = if params.is_empty() {
                "omit parentheses on an empty variant".into()
            } else {
                format!("'{}' requires {} payload(s)", name.text, params.len())
            };
            return Err(name.span.issue(Code::ARITY, message));
        }
        for (i, (p, arg)) in params.iter().zip(args).enumerate() {
            if p.label_required || arg.label.is_some() {
                label(
                    p.label.as_ref().map_or("_", |n| n.text.as_str()),
                    arg.label.as_ref(),
                    arg.value.span,
                )?;
            }
            self.argument_access(arg, Access::Value, i)?;
        }
        let mut layout = hint.and_then(|t| {
            if let Choice(id) = t
                && self.types.choices[&id].template == template
            {
                Some(id)
            } else {
                None
            }
        });
        let mut values = Vec::new();
        if layout.is_none() {
            let params = params.clone();
            let vars = decl.generics.clone();
            let mut sub = HashMap::new();
            for (arg, p) in args.iter().zip(&params) {
                let value = self.value(&arg.value)?;
                let Value(t) = value.ty else {
                    return Err(arg.value.span.issue(Code::TYPE, "payload requires a value"));
                };
                self.infer_arguments(&vars, &p.ty, t, &mut sub, arg.value.span)?;
                values.push(value);
            }
            let types = vars
                .iter()
                .map(|v| {
                    sub.get(&v.text).copied().ok_or_else(|| {
                        name.span.issue(
                            Code::TYPE,
                            format!(
                                "cannot infer '{}' for '{}', supply a typed context",
                                v.text, name.text
                            ),
                        )
                    })
                })
                .collect::<Result<_>>()?;
            let Choice(id) = self.types.instantiate(template, types, name.span)? else {
                unreachable!()
            };
            layout = Some(id);
        }
        let layout = layout.unwrap();
        let start = self.types.choices[&layout].starts[tag];
        for (i, arg) in args.iter().enumerate() {
            let expected = self.types.records[layout].fields[start + i].ty;
            if let Some(val) = values.get(i) {
                if val.ty != Value(expected) {
                    return Err(self.mismatch(arg.value.span, expected, val.ty));
                }
            } else {
                values.push(self.expect(&arg.value, expected)?);
            }
        }
        Ok(Expr::new(
            name.span,
            Value(Choice(layout)),
            Kind::Call {
                target: Target::Variant {
                    layout,
                    start,
                    tag: tag as i32,
                },
                args: values,
                writes: vec![],
            },
        ))
    }
}
