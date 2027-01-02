//! Local closures are lifted into ordinary checked functions. Hidden, immutable
//! parameters carry only referenced values. Their snapshots are initialized at
//! the declaration site, never when a call happens.
use super::*;
use ast::Kind as A;
use std::sync::Arc;

pub(super) struct Lifted {
    pub base: usize,
    pub selections: HashMap<(usize, String), String>,
    pub witnesses: BTreeMap<usize, usize>,
    pub functions: Vec<Option<ir::Function>>,
    pub instantiated: HashMap<(usize, Vec<Type>), Signature>,
    pub queue: std::collections::VecDeque<generics::Instance>,
}

impl Lifted {
    pub fn new(base: usize) -> Self {
        Self {
            base,
            selections: HashMap::new(),
            witnesses: BTreeMap::new(),
            functions: vec![],
            instantiated: HashMap::new(),
            queue: Default::default(),
        }
    }
}

pub(super) struct Closure {
    pub signature: Arc<Signature>,
    pub captures: Vec<Place>,
}

#[derive(Default)]
struct Environment {
    parameters: Vec<(Name, Type)>,
    constants: BTreeMap<usize, crate::constant::Constant>,
    captures: Vec<Place>,
    setup: ir::Block,
    closures: Vec<(Name, Arc<Closure>)>,
}

impl Checker<'_, '_> {
    pub(super) fn local_closure(&self, name: &Name) -> Result<Option<Arc<Closure>>> {
        let Some(local) = self.scopes.lookup(name) else {
            return Ok(None);
        };
        self.closures
            .get(&local.slot)
            .cloned()
            .map(Some)
            .ok_or_else(|| {
                name.span
                    .issue(Code::TYPE, format!("'{}' is not callable", name.text))
                    .note(local.declared, "binding declared here")
            })
    }

    fn parameter_types(
        &mut self,
        params: &[ast::Parameter],
        body: &ast::Block,
    ) -> Result<Vec<(Type, Rule)>> {
        let mut known = BTreeMap::new();
        let mut defaults = Vec::with_capacity(params.len());
        for p in params {
            if let Some(outer) = self.scopes.lookup(&p.name) {
                return Err(p
                    .name
                    .span
                    .issue(Code::DUPLICATE, "closure parameter shadows a binding")
                    .note(outer.declared, "already bound here"));
            }
            let default = p
                .default
                .as_ref()
                .map(|expr| self.evaluate_constant(expr))
                .transpose()?;
            if !matches!(p.ty, ast::Type::Infer(_)) {
                known.insert(
                    p.name.text.clone(),
                    self.types.signature_type(&p.ty, &self.substitutions)?,
                );
            } else if let Some(value) = &default {
                known.insert(p.name.text.clone(), value.ty());
            }
            defaults.push(default);
        }
        // Only uniquely constrained inputs are inferred. The call sites
        // cannot change the meaning of a closure defined above them.
        let constrain = |expr: &ast::Expr, ty: Type, known: &mut BTreeMap<String, Type>| {
            if let A::Name(name) = &expr.kind
                && params.iter().any(|p| p.name.text == name.text)
            {
                known.entry(name.text.clone()).or_insert(ty);
            }
        };
        for _ in 0..params.len() {
            let before = known.len();
            for expr in body {
                expr.visit(&mut |expr| match &expr.kind {
                    A::Binary { op, left, right } => {
                        if *op == Op::Equal {
                            for (a, b) in [(left, right), (right, left)] {
                                if let Some(ty) = self.operand_type(a, &known) {
                                    constrain(b, ty, &mut known);
                                }
                            }
                        } else {
                            let ty = [left, right]
                                .iter()
                                .filter_map(|e| self.operand_type(e, &known))
                                .find(|&t| matches!(t, Float | Decimal))
                                .unwrap_or(Int);
                            constrain(left, ty, &mut known);
                            constrain(right, ty, &mut known);
                        }
                    }
                    A::If { condition, .. }
                    | A::Loop {
                        control: ast::Loop::While(condition),
                        ..
                    } => constrain(condition, Bool, &mut known),
                    A::Call {
                        name,
                        receiver: None,
                        args,
                        ..
                    } => {
                        if let Some(sig) = self.signatures.get(&name.text)
                            && !matches!(sig.target, Target::Host(Host::PrintInt))
                            && let Ok(plan) = sig.bind(0, args, name, &name.text)
                        {
                            for (input, &(ty, _)) in plan.zip(&sig.params) {
                                if let Input::Supplied(_, arg) = input {
                                    constrain(&arg.value, ty, &mut known);
                                }
                            }
                        }
                    }
                    _ => {}
                });
            }
            if known.len() == before {
                break;
            }
        }
        params
            .iter()
            .zip(defaults)
            .map(|(p, default)| {
                let ty = known.get(&p.name.text).copied().ok_or_else(|| {
                    p.name.span.issue(
                        Code::TYPE,
                        format!(
                            "cannot infer type of '{}', add a type annotation",
                            p.name.text
                        ),
                    )
                })?;
                Ok((ty, Rule::checked(self.types, p, ty, default)?))
            })
            .collect()
    }

    pub(super) fn operand_type(
        &self,
        expr: &ast::Expr,
        known: &BTreeMap<String, Type>,
    ) -> Option<Type> {
        match &expr.kind {
            A::Int(_) | A::IntLimit(_) => Some(Int),
            A::Float(_) => Some(Float),
            A::Decimal(_) => Some(Decimal),
            A::Text(_) => Some(Text),
            A::Bool(_) => Some(Bool),
            A::Field(base, name) => {
                let Record(id) = self.operand_type(base, known)? else {
                    return None;
                };
                self.types.records[id]
                    .fields
                    .iter()
                    .find(|f| f.name == name.text)
                    .map(|f| f.ty)
            }
            A::Call { receiver, name, .. } => {
                if let Some(base) = receiver {
                    let ty = self.operand_type(base, known)?;
                    if name.text == "length"
                        && (ty.row_element(&self.types.elements).is_some()
                            || matches!(ty, Record(id) if self.types.maps.contains_key(&id)))
                    {
                        return Some(Int);
                    }
                    let key = format!("{}.{}", self.types.label(ty), name.text);
                    self.signatures.get(&key).map(|s| s.result)
                } else if let Some(local) = self.scopes.lookup(name) {
                    self.closures.get(&local.slot).map(|c| c.signature.result)
                } else {
                    self.signatures.get(&name.text).map(|s| s.result)
                }
            }
            A::Name(n) => known
                .get(&n.text)
                .copied()
                .or_else(|| self.scopes.lookup(n).map(|local| self.locals[local.slot])),
            _ => None,
        }
    }

    fn snapshot(&mut self, env: &mut Environment, name: Name, source: Place) -> Result<Place> {
        let span = name.span;
        let ty = source.ty;
        if self.types.has_view(ty) || self.types.has_exclusive(ty) {
            return Err(span.issue(
                Code::ESCAPE,
                "a closure cannot capture a view or exclusive buffer",
            ));
        }
        self.require_handled(Value(ty), span)?;
        let hidden = Name {
            span,
            text: format!("#capture{}", self.locals.len()),
        };
        let slot = self.declare(&hidden, ty, false)?;
        let capture = Place::new(slot, 0, ty);
        let get = Expr::new(span, Value(ty), Kind::Get(source));
        env.setup.push(Expr::new(
            span,
            Value(Unit),
            Kind::Set(capture, Box::new(get)),
        ));
        env.captures.push(capture);
        let parameter = Place::new(env.parameters.len(), 0, ty);
        // A nested closure can use a captured const in its own defaults.
        if let Some(value) = self.constants.get(&source.slot) {
            env.constants.insert(parameter.slot, value.clone());
        }
        env.parameters.push((name, ty));
        Ok(parameter)
    }

    fn capture(&mut self, body: &ast::Block) -> Result<Environment> {
        let mut used = BTreeMap::new();
        for expr in body {
            expr.visit(&mut |expr| {
                if let A::Name(n)
                | A::Call {
                    receiver: None,
                    name: n,
                    ..
                } = &expr.kind
                    && let Some(local) = self.scopes.lookup(n)
                {
                    used.entry(local.slot).or_insert_with(|| n.clone());
                }
            });
        }
        let mut env = Environment::default();
        for (slot, name) in used {
            if let Some(c) = self.closures.get(&slot).cloned() {
                let mut captures = vec![];
                for &p in &c.captures {
                    let hidden = Name {
                        span: name.span,
                        text: format!("#inherited{}", env.parameters.len()),
                    };
                    captures.push(self.snapshot(&mut env, hidden, p)?);
                }
                env.closures.push((
                    name,
                    Arc::new(Closure {
                        signature: c.signature.clone(),
                        captures,
                    }),
                ));
            } else {
                let place = Place::new(slot, 0, self.locals[slot]);
                self.snapshot(&mut env, name, place)?;
            }
        }
        Ok(env)
    }

    pub(super) fn closure(
        &mut self,
        name: &Name,
        params: &[ast::Parameter],
        body: &ast::Block,
    ) -> Result<Expr> {
        let types = self.parameter_types(params, body)?;
        let env = self.capture(body)?;
        let mut checker = Checker::new(
            self.types,
            self.signatures,
            vec![],
            Effects::new(),
            self.lifted,
            self.redundant.as_deref_mut(),
            self.sites.as_mut().map(|(i, sites)| (*i, &mut **sites)),
        );
        checker.substitutions.clone_from(&self.substitutions);
        checker.specializing = self.specializing;
        checker.constants = env.constants;
        let mut inputs = Vec::new();
        let mut rules = Vec::new();
        let mut spans = Vec::new();
        for (n, ty) in &env.parameters {
            checker.declare(n, *ty, false)?;
            inputs.push((*ty, Access::Value));
            rules.push(Rule::default());
            spans.push(n.span);
        }
        let mut mutable_params = vec![];
        for (param, (ty, rule)) in params.iter().zip(types) {
            let mutable = param.access == Access::Mut;
            if checker.types.has_view(ty) && param.access != Access::Value {
                return Err(param
                    .name
                    .span
                    .issue(Code::BORROW, "a view parameter is always read-only"));
            }
            let slot = checker.declare(&param.name, ty, mutable)?;
            if mutable {
                mutable_params.push(slot);
            }
            inputs.push((ty, param.access));
            rules.push(rule);
            spans.push(param.label.as_ref().unwrap_or(&param.name).span);
        }
        for (n, c) in env.closures {
            let slot = checker.declare(&n, Unit, false)?;
            checker.closures.insert(slot, c);
        }
        let checked = checker.block(body)?;
        checker.finish()?;
        let Value(result) = tail(&checked) else {
            return Err(name.span.issue(
                Code::TYPE,
                "cannot infer the return type of a closure with no normal exit",
            ));
        };
        if checker.types.has_view(result) {
            return Err(name
                .span
                .issue(Code::ESCAPE, "a borrowed view cannot escape its closure"));
        }
        let function = ir::Function {
            allowed: Effects::new(),
            failures: None,
            published: false,
            no_alloc: false,
            effects: Effects::new(),
            locals: checker.locals,
            writable: checker.writable,
            result_bindings: checker.result_bindings,
            params: inputs.iter().map(|p| p.1).collect(),
            mutable_params,
            direct_params: Default::default(),
            shared_params: Default::default(),
            drops: vec![],
            view_sources: checker.view_sources,
            result,
            fails: false,
            body: checked,
        };
        let target = Target::Function(self.lifted.base + self.lifted.functions.len());
        let sig = Signature {
            target,
            params: inputs,
            result,
            failures: None,
            success: result,
            effects: Effects::new(),
            span: Some(name.span),
            rules,
            param_spans: spans,
        };
        sig.check_layout(self.types, name.span)?;
        self.lifted.functions.push(Some(function));
        let slot = self.declare(name, Unit, false)?;
        self.closures.insert(
            slot,
            Arc::new(Closure {
                signature: Arc::new(sig),
                captures: env.captures,
            }),
        );
        let kind = if env.setup.is_empty() {
            Kind::Unit
        } else {
            Kind::Sequence(env.setup)
        };
        Ok(Expr::new(name.span, Value(Unit), kind))
    }
}
