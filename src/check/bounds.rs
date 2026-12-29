//! A bound is checked against an opaque parameter before specialization.
//! Record the selected interface at the call site, so the specialized body
//! cannot switch to an ordinary method with the same name.
use super::*;

pub(super) fn require(
    types: &Types,
    decl: &ast::Function,
    sub: &generics::Substitution,
    at: Span,
) -> Result<()> {
    for (name, view) in &decl.bounds {
        let ty = sub[name];
        let implemented = match ty {
            Parameter(id) => types.bounds.get(&id) == Some(&view.text),
            _ => types
                .source
                .implementations
                .iter()
                .any(|i| i.owner.text == types.label(ty) && i.interface.text == view.text),
        };
        if !implemented {
            return Err(at
                .issue(
                    Code::TYPE,
                    format!("{} does not implement '{}'", types.label(ty), view.text),
                )
                .note(view.span, "required by this bound"));
        }
    }
    Ok(())
}

pub(super) fn resolved_key(ty: Type, types: &Types, view: &str, method: &str) -> String {
    match ty {
        Parameter(id) => format!("$parameter:{id}:{view}.{method}"),
        _ => format!(
            "$static:{}",
            interfaces::member(types.label(ty), view, method)
        ),
    }
}

impl Checker<'_, '_> {
    pub(super) fn selected_method(&mut self, ty: Type, name: &Name) -> String {
        if let Parameter(id) = ty
            && let Some(view) = self.types.bounds.get(&id)
        {
            self.lifted.selections.insert(name.span.start, view.clone());
        }
        if let Some(view) = self.lifted.selections.get(&name.span.start) {
            return resolved_key(ty, self.types, view, &name.text);
        }
        format!("{}.{}", self.types.label(ty), name.text)
    }
}

/// Opaque calls exist only in declaration checks. Every reachable invocation
/// has a specialized target. Preserve a well-typed function index even in
/// builds that retain unreachable generic declarations for inspection.
pub(super) fn abstract_method(
    sig: &mut Signature,
    lifted: &mut closure::Lifted,
    decl: usize,
) -> Result<()> {
    let site = sig.span.unwrap();
    if lifted.witnesses.len() >= 8192 {
        return Err(site.issue(Code::LIMIT, "too many constrained methods"));
    }
    let target = lifted.base + lifted.functions.len();
    lifted.witnesses.insert(target, decl);
    sig.target = Target::Function(target);
    let params: Vec<_> = sig.params.iter().map(|p| p.1).collect();
    let mutable_params = params
        .iter()
        .enumerate()
        .filter_map(|(i, a)| (*a == Access::Mut).then_some(i))
        .collect();
    lifted.functions.push(Some(ir::Function {
        locals: sig.params.iter().map(|p| p.0).collect(),
        params,
        mutable_params,
        drops: vec![],
        view_sources: BTreeMap::new(),
        result: sig.success,
        fails: sig.failures.is_some(),
        body: vec![Expr::new(site, Never, Kind::Unreachable)],
    }));
    Ok(())
}

/// No concrete root may call a generic template or a declaration-only
/// witness, even indirectly through a closure or another specialization.
pub(super) fn verify_calls(
    source: &ast::Module,
    functions: &mut [ir::Function],
    witnesses: &BTreeMap<usize, usize>,
) -> Result<()> {
    if source.interfaces.is_empty() && source.functions.iter().all(|f| f.generics.is_empty()) {
        return Ok(());
    }
    let abstract_target = |i: usize| {
        if let Some(decl) = source.functions.get(i) {
            !decl.generics.is_empty() || (decl.requirement() && decl.type_method())
        } else {
            witnesses
                .get(&i)
                .is_some_and(|&decl| source.functions[decl].requirement())
        }
    };
    let mut roots: Vec<_> = (0..source.functions.len())
        .filter(|&i| !abstract_target(i))
        .collect();
    let mut done = vec![false; functions.len()];
    while let Some(i) = roots.pop() {
        if std::mem::replace(&mut done[i], true) {
            continue;
        }
        for line in &mut functions[i].body {
            let mut violation = None;
            line.visit_mut(&mut |expr| {
                if let Kind::Call {
                    target: Target::Function(index),
                    ..
                } = expr.kind
                {
                    if abstract_target(index) {
                        violation = Some(expr.span);
                    } else {
                        roots.push(index);
                    }
                }
            });
            if let Some(span) = violation {
                return Err(span.issue(
                    Code::BACKEND,
                    "concrete call targets an abstract declaration",
                ));
            }
        }
    }
    Ok(())
}
