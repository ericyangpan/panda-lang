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
    let params: Vec<_> = f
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
        .collect::<Result<_>>()?;
    let rules = f
        .params
        .iter()
        .zip(&params)
        .map(|(p, &(ty, _))| Rule::declared(types, p, ty))
        .collect::<Result<_>>()?;
    let signature = Signature {
        target: Target::Function(index),
        params,
        failures,
        success: result,
        result: failures.map_or(result, |set| types.outcome(result, set)),
        effects,
        span: Some(f.name.span),
        rules,
        // Bundled declarations reuse an application span for linking. It
        // may belong to an unrelated call or import, never a parameter.
        param_spans: if library::bundled(f) {
            vec![]
        } else {
            f.params
                .iter()
                .map(|p| p.label.as_ref().unwrap_or(&p.name).span)
                .collect()
        },
    };
    signature.check_layout(types, f.name.span)?;
    Ok(signature)
}

/// Resolve Self as soon as the extension's type parameters are known.
/// The declaration uses opaque values and calls supply concrete values.
pub(super) fn bind_owner(
    types: &mut Types,
    f: &ast::Function,
    sub: &mut Substitution,
    at: Span,
) -> Result<()> {
    if f.owner_parameters == 0 || sub.contains_key("Self") {
        return Ok(());
    }
    let Some(args) = f.generics[..f.owner_parameters]
        .iter()
        .map(|p| sub.get(&p.text).copied())
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(());
    };
    let owner = f.owner.as_ref().unwrap();
    let id = types.record_template(&owner.text).unwrap();
    sub.insert("Self".into(), Record(types.apply_record(id, args, at)?));
    Ok(())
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

    // For inference a factory's Self carries all owner parameters, even
    // when nested in a collection or an optional result.
    fn pattern<'a>(&self, ty: &'a ast::Type) -> std::borrow::Cow<'a, ast::Type> {
        fn expand(ty: &mut ast::Type, f: &ast::Function) {
            match ty {
                ast::Type::Named(n) if n.text == "Self" => {
                    *ty = ast::Type::Applied(
                        f.owner.clone().unwrap(),
                        f.generics[..f.owner_parameters]
                            .iter()
                            .cloned()
                            .map(ast::Type::Named)
                            .collect(),
                    );
                }
                ast::Type::Applied(_, args) => {
                    for t in args {
                        expand(t, f);
                    }
                }
                ast::Type::Result(_, ok, _) => expand(ok, f),
                _ => {}
            }
        }
        if self.decl.owner_parameters == 0 || self.sub.contains_key("Self") {
            std::borrow::Cow::Borrowed(ty)
        } else {
            let mut result = ty.clone();
            expand(&mut result, self.decl);
            std::borrow::Cow::Owned(result)
        }
    }

    pub(super) fn bind_item(&mut self, item: Type) {
        self.sub.insert(self.decl.generics[0].text.clone(), item);
    }

    pub(super) fn receiver(&mut self, checker: &Checker<'_, '_>, ty: Type, at: Span) -> Result<()> {
        if self.decl.owner.is_some() {
            self.sub.insert("Self".into(), ty);
        }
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
        declared: Type,
        arg: &ast::Expr,
    ) -> Result<Expr> {
        let pattern = self.pattern(&self.decl.params[index].ty);
        let ty = pattern.as_ref();
        if self.needs_inference(ty) {
            let actual = checker.expr(arg)?;
            let Value(t) = actual.ty else {
                return Err(arg.span.issue(Code::TYPE, "argument requires a value"));
            };
            checker.infer_arguments(&self.decl.generics, ty, t, &mut self.sub, arg.span)?;
            bind_owner(checker.types, self.decl, &mut self.sub, arg.span)?;
            associated::project(checker.types, self.decl, &mut self.sub, arg.span)?;
            // A mismatched outer type (e.g. View for Array[T]) can leave T
            // unbound. Report the original parameter at the argument site.
            if self.needs_inference(ty) {
                return Err(checker.mismatch(arg.span, declared, actual.ty));
            }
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
        let result = self.pattern(&self.decl.result);
        if let Some(t) = hint
            && self.needs_inference(&result)
        {
            checker.infer_arguments(&self.decl.generics, &result, t, &mut self.sub, site)?;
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
        bind_owner(checker.types, self.decl, &mut self.sub, site)?;
        associated::project(checker.types, self.decl, &mut self.sub, site)?;
        if let Some(
            op @ ("unique"
            | "unique?"
            | "duplicates"
            | "frequencies"
            | "union"
            | "intersection"
            | "difference"
            | "symmetric_difference"
            | "subset?"
            | "disjoint?"),
        ) = self.decl.name.text.strip_prefix("std.collections.")
            && !args[0].map_key()
        {
            let item = checker.types.label(args[0]);
            return Err(site
                .issue(
                    Code::TYPE,
                    format!("collections.{op} requires a map key, found '{item}'"),
                )
                .with(json!({"constraint":"mapKey","requested":item})));
        }
        if let Some(method) = library::array_search(self.decl)
            && !args[0].supports_array_search()
        {
            let item = checker.types.label(args[0]);
            return Err(site
                .issue(
                    Code::TYPE,
                    format!("Array.{method} requires elements that support '==', found '{item}'"),
                )
                .with(json!({"constraint":"equality","requested":item})));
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
        let specialized =
            signature(checker.types, self.decl, id, &self.sub, declared).map_err(|mut error| {
                // An SDK signature can be shared by unrelated calls. Its
                // synthetic span is not the use requesting this specialization.
                if library::bundled(self.decl) && error.span == self.decl.name.span {
                    error.span = site;
                }
                error
            })?;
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
        receiver: Option<&ast::Expr>,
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
        let mut sub = HashMap::new();
        // A transparent alias of a closed record fixes its type arguments.
        // A call through the open name may supply or infer those arguments.
        if decl.type_method()
            && let Some(owner) = receiver.and_then(|s| self.static_owner(s))
            && (decl.owner_parameters == 0
                || matches!(owner, Record(id) if self.types.record_args.contains_key(&id)))
        {
            sub.insert("Self".into(), owner);
            if let Record(id) = owner
                && let Some((_, args)) = self.types.record_args.get(&id)
            {
                for (p, arg) in decl.generics.iter().take(decl.owner_parameters).zip(args) {
                    sub.insert(p.text.clone(), *arg);
                }
            }
        }
        let explicit = if decl.type_method() && !sub.contains_key("Self") {
            &decl.generics[..]
        } else {
            &decl.generics[decl.owner_parameters..]
        };
        if !arguments.is_empty() && arguments.len() != explicit.len() {
            return Err(site.issue(
                Code::ARITY,
                format!(
                    "expected {} type argument(s), found {}",
                    explicit.len(),
                    arguments.len()
                ),
            ));
        }
        for (p, arg) in explicit.iter().zip(arguments) {
            sub.insert(
                p.text.clone(),
                self.types.signature_type(arg, &self.substitutions)?,
            );
        }
        bind_owner(self.types, decl, &mut sub, site)?;
        associated::project(self.types, decl, &mut sub, site)?;
        Ok(Some(Application { index, decl, sub }))
    }
}
