//! Check the pre-optimization IR. Backwards propagation over call edges gives
//! recursive private helpers the same proof rules as ordinary helpers.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy)]
enum Fact {
    Site(Span, &'static str),
    Via(Span, usize),
    Boundary(Span, usize),
}

fn propagate(facts: &mut [Option<Fact>], callers: &[Vec<(usize, Span)>]) {
    let mut queue: VecDeque<_> = facts
        .iter()
        .enumerate()
        .filter_map(|(i, f)| f.is_some().then_some(i))
        .collect();
    while let Some(callee) = queue.pop_front() {
        for &(caller, at) in &callers[callee] {
            if facts[caller].is_none() {
                facts[caller] = Some(Fact::Via(at, callee));
                queue.push_back(caller);
            }
        }
    }
}

pub(crate) fn allocation(expr: &Expr) -> Option<&'static str> {
    use Collection::*;
    match &expr.kind {
        Kind::Array(_) => Some("array literal"),
        Kind::Loop {
            control: ir::Loop::For(_, source),
            ..
        } if matches!(source.ty, Value(Scalars | Graphemes)) => {
            Some("text segment materialization")
        }
        Kind::Call {
            target: Target::Collection(op),
            writes,
            ..
        } => match op {
            Elements(_) => Some("array literal"),
            Allocate { .. } => Some("collection construction"),
            Words => Some("String.words"),
            Append => Some("array growth or copy-on-write"),
            Thaw => Some("array conversion to exclusive storage"),
            TrimLast | Fill | Write if !writes[0].ty.exclusive() => Some("array copy-on-write"),
            PopOwned | TrimLast | Count | Length | Read | KeyHash | KeyEqual | View | Slice
            | Freeze | Fill | Write => None,
        },
        Kind::Call {
            target: Target::Host(Host::Standard(op)),
            ..
        } if op.allocates() => Some(op.contract().name),
        Kind::Call {
            target: Target::Host(Host::ReadStdin),
            ..
        } => Some("read_stdin"),
        Kind::Call {
            target: Target::Host(Host::ReadLine),
            ..
        } => Some("std.io.read_line"),
        Kind::Call {
            target: Target::Json(_),
            ..
        } => Some("JSON codec workspace"),
        Kind::Call {
            target: Target::Host(Host::ReadFile),
            ..
        } => Some("std.fs.read"),
        Kind::Call {
            target: Target::Host(Host::ReadFileBytes),
            ..
        } => Some("std.fs.read_bytes"),
        Kind::Call {
            target: Target::Host(Host::CreateFile),
            ..
        } => Some("std.fs.create staging"),
        Kind::Call {
            target: Target::Host(Host::NetworkRequest),
            ..
        } => Some("std.net.request"),
        Kind::Call {
            target:
                Target::Numeric(
                    ir::Numeric::DecimalToFloat { .. }
                    | ir::Numeric::FloatToDecimal { round: true },
                ),
            ..
        } => Some("decimal conversion workspace"),
        _ => None,
    }
}

fn call_name(f: &ast::Function) -> String {
    let name = &f.name.text;
    if let Some(method) = name.strip_prefix("$std.array.") {
        format!("Array.{method}")
    } else if let Some(method) = name.strip_prefix("$std.map.") {
        format!("Map.{method}")
    } else if let Some(method) = name.strip_prefix("$std.option.") {
        format!("Option.{method}")
    } else if name.starts_with("$std.json.encode_") {
        format!("{}.encode", crate::derive::ENCODABLE)
    } else if name.starts_with("$std.json.decode_") {
        format!("{}.decode", crate::derive::DECODABLE)
    } else {
        key(f)
    }
}

pub(super) fn check(
    module: &ast::Module,
    functions: &mut [ir::Function],
    specializations: &BTreeMap<usize, usize>,
) -> Result<()> {
    let groups = crate::sets::Sets::collect("restriction", &module.restrictions)?;
    let verify = |names: &[Name]| -> Result<()> {
        for name in groups.expand(names) {
            if name.text != "HeapAlloc" {
                return Err(name.span.issue(
                    Code::UNKNOWN,
                    format!("unknown restriction '{}'", name.text),
                ));
            }
        }
        Ok(())
    };
    let other_groups: std::collections::BTreeSet<_> = module
        .effects
        .iter()
        .chain(&module.errors)
        .map(|(name, _)| &name.text)
        .collect();
    for (n, members) in &module.restrictions {
        if other_groups.contains(&n.text) {
            return Err(n.span.issue(Code::DUPLICATE, "duplicate restriction group"));
        }
        verify(members)?;
    }
    let original = |i: usize| specializations.get(&i).copied().unwrap_or(i);
    let decl = |i| module.functions.get(original(i));
    let name = |i| decl(i).map(call_name).unwrap_or_else(|| "<closure>".into());
    let generated = |i| {
        decl(i).is_some_and(|f| {
            library::bundled(f)
                || module
                    .generated_from
                    .is_some_and(|start| original(i) >= start)
        })
    };
    for f in &module.functions {
        verify(&f.forbids)?;
    }
    let roots: Vec<_> = (0..functions.len())
        .filter(|&i| decl(i).is_some_and(|f| !f.forbids.is_empty()))
        .collect();
    if roots.is_empty() {
        return Ok(());
    }
    let mut violations = vec![None; functions.len()];
    let mut unknown = vec![None; functions.len()];
    let mut callers = vec![vec![]; functions.len()];
    for (i, f) in functions.iter_mut().enumerate() {
        for line in &mut f.body {
            line.visit_mut(&mut |expr| {
                if let Some(op) = allocation(expr) {
                    violations[i].get_or_insert(Fact::Site(expr.span, op));
                }
                if let Kind::Call { target, .. } = expr.kind {
                    match target {
                        Target::Function(callee) => {
                            if decl(callee).is_some_and(|f| f.binding.is_some()) {
                                violations[i].get_or_insert(Fact::Site(
                                    expr.span,
                                    "native zlib workspace and output",
                                ));
                            } else if decl(callee).is_some_and(|f| {
                                f.forbids.is_empty()
                                    && module.visibility(f.name.span) != ast::Visibility::Private
                            }) {
                                unknown[i].get_or_insert(Fact::Boundary(expr.span, callee));
                            } else {
                                callers[callee].push((i, expr.span));
                            }
                        }
                        Target::Host(
                            Host::PrintText
                            | Host::PrintInt
                            | Host::PrintFloat
                            | Host::PrintDecimal,
                        ) => {
                            unknown[i].get_or_insert(Fact::Site(expr.span, "Console.print"));
                        }
                        _ => {}
                    }
                }
            });
        }
    }
    // Unpublished calls end a proof path. Their implementation is irrelevant
    // even if indexing the same package happens to expose its body.
    for (code, mut facts) in [(Code::ALLOCATION, violations), (Code::UNPROVEN, unknown)] {
        propagate(&mut facts, &callers);
        let Some(&root) = roots.iter().find(|&&r| facts[r].is_some()) else {
            continue;
        };
        let mut path = vec![name(root)];
        let mut calls = vec![];
        let mut current = root;
        // Linked SDK bodies share synthetic source anchors. Keep the first
        // application call across consecutive generated frames. A callback
        // into user code restores ordinary attribution at its own sites.
        let mut sdk_call = None;
        let (at, op) = loop {
            match facts[current].unwrap() {
                Fact::Site(at, op) => break (at, op),
                Fact::Boundary(at, callee) => {
                    path.push(name(callee));
                    calls.push((
                        decl(callee).unwrap().name.span,
                        "no published guarantee".into(),
                    ));
                    break (at, "call without a published HeapAlloc guarantee");
                }
                Fact::Via(at, callee) => {
                    current = callee;
                    if generated(current) {
                        if sdk_call.is_none() {
                            let label = name(current);
                            path.push(label.clone());
                            sdk_call = Some((at, label));
                        }
                        continue;
                    }
                    let label = name(current);
                    let (site, via) = sdk_call.take().unwrap_or_else(|| (at, label.clone()));
                    calls.push((site, format!("call to {via}")));
                    path.push(label);
                }
            }
        };
        let source = decl(root).unwrap();
        let at = sdk_call.as_ref().map_or(at, |(site, _)| *site);
        let reason = if code == Code::ALLOCATION {
            if let Some((_, label)) = sdk_call {
                format!("forbids HeapAlloc but {label} may allocate ({op})")
            } else {
                format!("forbids HeapAlloc but {op} may allocate")
            }
        } else {
            format!("cannot prove 'forbids HeapAlloc' for {op}")
        };
        let mut issue = at
            .issue(code, reason)
            .with(json!({"restriction":"HeapAlloc","operation":op,"callPath":path}))
            .enclosing(name(root), source.name.span)
            .note(source.forbids[0].span, "allocation guarantee declared here");
        for (at, label) in calls {
            issue = issue.note(at, label);
        }
        return Err(issue);
    }
    Ok(())
}
