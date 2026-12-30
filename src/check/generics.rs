//! Validate each declaration with distinct opaque parameters first. A FIFO
//! work list interns calls before checking their bodies, including recursion.
use super::*;
pub(super) type Substitution = HashMap<String, Type>;
pub(super) struct Instance {
    pub decl: usize,
    pub signature: Signature,
    pub sub: Substitution,
}

pub(super) fn signature(
    types: &mut Types,
    f: &ast::Function,
    index: usize,
    sub: &Substitution,
    effects: Effects,
) -> Result<Signature> {
    let result = types.signature_type(&f.result, sub)?;
    if types.has_view(result) {
        return Err(f
            .name
            .span
            .issue(Code::ESCAPE, "a borrowed view cannot escape its function"));
    }
    if f.name.text.ends_with('?') && result != Bool {
        return Err(f
            .name
            .span
            .issue(Code::TYPE, "a predicate must return Bool"));
    }
    let failures = types.projected_errors(&f.fails, sub)?;
    let signature = Signature {
        target: Target::Function(index),
        params: f
            .params
            .iter()
            .map(|p| {
                let ty = if p.name.text == "@"
                    && f.requirement()
                    && let Some(receiver) = sub.get("Self")
                {
                    *receiver
                } else {
                    types.signature_type(&p.ty, sub)?
                };
                Ok((ty, p.access))
            })
            .collect::<Result<_>>()?,
        failures,
        success: result,
        result: failures.map_or(result, |set| types.outcome(result, set)),
        effects,
        span: Some(f.name.span),
        labels: f
            .params
            .iter()
            .map(|p| p.label.as_ref().map(|n| n.text.clone()))
            .collect(),
        param_spans: f
            .params
            .iter()
            .map(|p| p.label.as_ref().unwrap_or(&p.name).span)
            .collect(),
    };
    signature.check_layout(types, f.name.span)?;
    Ok(signature)
}

pub(super) struct Application<'m> {
    index: usize,
    decl: &'m ast::Function,
    sub: Substitution,
}

pub(super) fn needs_inference(ty: &ast::Type, vars: &[Name], sub: &Substitution) -> bool {
    match ty {
        ast::Type::Named(n) => vars.iter().any(|p| p.text == n.text) && !sub.contains_key(&n.text),
        ast::Type::Applied(_, args) => args.iter().any(|t| needs_inference(t, vars, sub)),
        ast::Type::Result(_, inner, _) => needs_inference(inner, vars, sub),
        _ => false,
    }
}

impl Application<'_> {
    fn needs_inference(&self, ty: &ast::Type) -> bool {
        needs_inference(ty, &self.decl.generics, &self.sub)
    }

    pub(super) fn bind_item(&mut self, item: Type) {
        self.sub.insert(self.decl.generics[0].text.clone(), item);
    }

    pub(super) fn receiver(&mut self, checker: &Checker<'_, '_>, ty: Type, at: Span) -> Result<()> {
        checker.infer_arguments(
            &self.decl.generics,
            &self.decl.params[0].ty,
            ty,
            &mut self.sub,
            at,
        )
    }

    pub(super) fn argument(
        &mut self,
        checker: &mut Checker<'_, '_>,
        index: usize,
        arg: &ast::Expr,
    ) -> Result<Expr> {
        let ty = &self.decl.params[index].ty;
        if self.needs_inference(ty) {
            let actual = checker.expr(arg)?;
            let Value(t) = actual.ty else {
                return Err(arg.span.issue(Code::TYPE, "argument requires a value"));
            };
            checker.infer_arguments(&self.decl.generics, ty, t, &mut self.sub, arg.span)?;
            associated::project(checker.types, self.decl, &mut self.sub, arg.span)?;
            let expected = checker.types.signature_type(ty, &self.sub)?;
            if t != expected {
                return Err(checker.mismatch(arg.span, expected, actual.ty));
            }
            Ok(actual)
        } else {
            let expected = checker.types.signature_type(ty, &self.sub)?;
            checker.expect(arg, expected)
        }
    }

    pub(super) fn finish(
        mut self,
        checker: &mut Checker<'_, '_>,
        hint: Option<Type>,
        site: Span,
    ) -> Result<Signature> {
        if let Some(t) = hint
            && self.needs_inference(&self.decl.result)
        {
            checker.infer_arguments(
                &self.decl.generics,
                &self.decl.result,
                t,
                &mut self.sub,
                site,
            )?;
        }
        let args = self
            .decl
            .generics
            .iter()
            .map(|p| {
                self.sub.get(&p.text).copied().ok_or_else(|| {
                    site.issue(
                        Code::TYPE,
                        format!(
                            "cannot infer '{}', supply an explicit type argument",
                            p.text
                        ),
                    )
                })
            })
            .collect::<Result<Vec<_>>>()?;
        associated::project(checker.types, self.decl, &mut self.sub, site)?;
        if self.decl.name.text == "std.collections.unique" && !args[0].map_key() {
            let item = checker.types.label(args[0]);
            return Err(site
                .issue(
                    Code::TYPE,
                    format!("collections.unique requires a map key, found '{item}'"),
                )
                .with(json!({"constraint":"mapKey","requested":item})));
        }
        let key = (self.index, args);
        if let Some(existing) = checker.lifted.instantiated.get(&key) {
            return Ok(existing.clone());
        }
        if checker.lifted.instantiated.len() >= 2048 {
            return Err(site.issue(Code::LIMIT, "generic specialization limit exceeded"));
        }
        let id = checker.lifted.base + checker.lifted.functions.len();
        let declared = associated::effects(checker.types, self.decl, &self.sub)?;
        let specialized = signature(checker.types, self.decl, id, &self.sub, declared)?;
        checker.lifted.instantiated.insert(key, specialized.clone());
        checker.lifted.functions.push(None);
        checker.lifted.queue.push_back(Instance {
            decl: self.index,
            signature: specialized.clone(),
            sub: self.sub,
        });
        Ok(specialized)
    }
}

impl<'m> Checker<'_, 'm> {
    pub(super) fn application(
        &mut self,
        sig: &Signature,
        arguments: &[ast::Type],
        site: Span,
    ) -> Result<Option<Application<'m>>> {
        let Some((index, decl)) = (match sig.target {
            Target::Function(i) => self
                .types
                .source
                .functions
                .get(i)
                .map(|d| (i, d))
                .filter(|(_, d)| !d.generics.is_empty()),
            _ => None,
        }) else {
            if !arguments.is_empty() {
                return Err(site.issue(Code::ARITY, "this call accepts no type arguments"));
            }
            return Ok(None);
        };
        if !arguments.is_empty() && arguments.len() != decl.generics.len() {
            return Err(site.issue(
                Code::ARITY,
                format!(
                    "expected {} type argument(s), found {}",
                    decl.generics.len(),
                    arguments.len()
                ),
            ));
        }
        let mut sub = HashMap::new();
        for (p, arg) in decl.generics.iter().zip(arguments) {
            sub.insert(
                p.text.clone(),
                self.types.signature_type(arg, &self.substitutions)?,
            );
        }
        associated::project(self.types, decl, &mut sub, site)?;
        Ok(Some(Application { index, decl, sub }))
    }
}
