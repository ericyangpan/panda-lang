mod arguments;
use arguments::{Input, Rule};
mod arrays;
mod associated;
mod bounds;
mod closure;
pub(crate) mod codec;
mod construct;
pub(crate) mod costs;
mod domains;
mod generics;
pub(crate) mod interfaces;
mod library;
pub(crate) use library::collections_sdk;
mod numeric;
mod patterns;
mod test_access;
mod variants;

use crate::{
    Code,
    effects::{self, Effects},
};
use crate::{
    Span,
    ast::{self, Access, Name, Op},
    bindings::Scopes,
    diagnostic::Result,
    ir::{self, Collection, Expr, Host, Kind, Place, Target, Ty, Ty::*, Type, Type::*},
    records::Types,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone)]
struct Signature {
    target: Target,
    params: Vec<(Type, Access)>,
    result: Type,
    failures: Option<usize>,
    success: Type,
    effects: Effects,
    span: Option<Span>,
    rules: Vec<Rule>,
    param_spans: Vec<Span>,
}

fn argument_count_error(at: Span, key: &str, expected: usize, actual: usize) -> crate::Diagnostic {
    at.issue(
        Code::ARITY,
        format!("'{key}' expects {expected} argument(s), found {actual}"),
    )
    .with(json!({"expected":expected,"actual":actual}))
}

fn check_ordinary_label(i: usize, arg: &ast::Argument, label: &str) -> Result<()> {
    if arg.label.is_some() {
        check_argument_label(i, arg, Some(label), None)?;
    }
    Ok(())
}

fn check_argument_label(
    i: usize,
    arg: &ast::Argument,
    expected: Option<&str>,
    declared: Option<Span>,
) -> Result<()> {
    let actual = arg.label.as_ref().map(|n| n.text.as_str());
    if actual != expected {
        let span = arg.label.as_ref().map_or(arg.value.span, |n| n.span);
        let message = match (expected, actual) {
            (Some(label), None) => format!("expected argument label '{label}:'"),
            (Some(label), Some(got)) => {
                format!("expected argument label '{label}:', found '{got}:'")
            }
            (None, Some(got)) => {
                format!("unexpected argument label '{got}:' on a positional argument")
            }
            _ => unreachable!(),
        };
        let mut issue = span.issue(Code::LABEL, message).with(json!({
            "argument":i, "expected":expected.unwrap_or("_"), "actual":actual.unwrap_or("_")
        }));
        if let Some(at) = declared {
            issue = issue.note(at, "parameter declared here");
        }
        return Err(issue);
    }
    Ok(())
}

impl Signature {
    fn check_layout(&self, types: &Types, at: Span) -> Result<()> {
        // Wasm counts scalar values after flattening records. The return list
        // includes successful write-backs and the optional failure tag.
        let mut inputs = 0;
        let mut outputs = types.width(self.result);
        for &(ty, access) in &self.params {
            let width = types.width(ty);
            inputs += width;
            if access == Access::Mut {
                outputs += width;
            }
        }
        for (kind, size) in [("parameters", inputs), ("results", outputs)] {
            if size > 1000 {
                return Err(at
                    .issue(
                        Code::LIMIT,
                        format!("Wasm allows at most 1000 scalar {kind}, found {size}"),
                    )
                    .with(json!({"limit":1000,"actual":size})));
            }
        }
        Ok(())
    }
}

type Signatures = HashMap<String, Signature>;

pub(crate) fn key(f: &ast::Function) -> String {
    match (&f.owner, &f.implementation) {
        (Some(owner), Some(view)) => interfaces::member(&owner.text, &view.text, &f.name.text),
        (Some(owner), None) => format!("{}.{}", owner.text, f.name.text),
        (None, _) => f.name.text.clone(),
    }
}

fn text_collections(signatures: &mut Signatures) {
    use Collection::*;
    for (name, operation, receiver, result) in [
        ("String.bytes", View, Text, ViewByte),
        ("String.words", Words, Text, ArrayText),
        ("String.scalars", View, Text, Scalars),
        ("String.graphemes", View, Text, Graphemes),
        ("String.Scalars.count", Count, Scalars, Int),
        ("String.Graphemes.count", Count, Graphemes, Int),
    ] {
        signatures.insert(
            name.into(),
            Signature {
                target: Target::Collection(operation),
                params: vec![(receiver, Access::Value)],
                result,
                success: result,
                failures: None,
                effects: Effects::new(),
                span: None,
                rules: vec![],
                param_spans: vec![],
            },
        );
    }
}

pub(crate) struct MethodSite {
    pub caller: usize,
    pub target: usize,
    pub span: Span,
}

// A receiver can be known while the member name or arguments are incomplete.
// Only editor and inspection queries need this additional information.
pub(crate) struct BuiltinSite {
    pub name: Name,
    pub caller: String,
    pub receiver: String,
    pub owner: &'static str,
    writable: bool,
    place: bool,
    pub packed: bool,
    searchable: bool,
    owned_elements: bool,
    result_query: bool,
}

impl BuiltinSite {
    pub fn permits(&self, name: &str) -> bool {
        match name {
            _ if self.owner == "Result" => self.result_query,
            _ if self.owned_elements && self.owner == "Option" => !self.place && name != "value_or",
            _ if self.owned_elements && !library::owned_array_method(name) => false,
            "fill!" if self.packed => false,
            "view" if matches!(self.owner, "Array" | "Buffer") => self.place,
            name if name.ends_with('!') => self.writable,
            name if self.owner == "Array" && library::ARRAY_SEARCH.contains(&name) => {
                self.searchable
            }
            _ => true,
        }
    }
}

#[derive(Default)]
pub(crate) struct MethodSites {
    pub test_helpers: BTreeSet<String>,
    pub declarations: Vec<MethodSite>,
    pub builtins: Option<Vec<BuiltinSite>>,
}

pub(crate) fn lower(module: &ast::Module) -> Result<ir::Module> {
    crate::stack::run(module.deep, || lower_inner(module, None, None, None))
}

// Record resolved receivers before checking arguments and effects. Checking
// other functions after the first broken call is for queries only. A partial
// program never reaches either code generator.
pub(crate) fn index(
    module: &ast::Module,
    sites: &mut MethodSites,
    markers: Option<&mut Vec<Span>>,
    extra: Option<&mut Vec<crate::Diagnostic>>,
) -> Result<ir::Module> {
    crate::stack::run(module.deep, || {
        lower_inner(module, markers, Some(sites), extra)
    })
}

pub(crate) const MAX_DIAGNOSTICS: usize = 32;

fn lower_inner(
    module: &ast::Module,
    mut redundant: Option<&mut Vec<Span>>,
    mut sites: Option<&mut MethodSites>,
    mut extra: Option<&mut Vec<crate::Diagnostic>>,
) -> Result<ir::Module> {
    let linked = library::link(module)?;
    let module = linked.as_ref();
    let mut types = Types::collect(module)?;
    associated::collect(&mut types)?;
    let mut signatures = Signatures::new();
    codec::signatures(&mut types, &mut signatures);
    for &op in crate::standard::OPS {
        let c = op.contract();
        let success = c.output.ty();
        let failures = c.failure.map(|tag| tag as usize - 1);
        signatures.insert(
            c.name.into(),
            Signature {
                target: Target::Host(Host::Standard(op)),
                params: c
                    .inputs
                    .iter()
                    .map(|(arg, _)| (arg.ty(), Access::Value))
                    .collect(),
                result: failures.map_or(success, |set| types.outcome(success, set)),
                failures,
                success,
                effects: c.effect.into_iter().map(str::to_owned).collect(),
                span: None,
                rules: c
                    .inputs
                    .iter()
                    .map(|(_, label)| {
                        if label.required {
                            Rule::named(label.name)
                        } else {
                            Rule::ordinary(label.name)
                        }
                    })
                    .collect(),
                param_spans: vec![],
            },
        );
    }
    signatures.insert(
        "assert".into(),
        Signature {
            target: Target::Assert,
            params: vec![(Bool, Access::Value)],
            result: Unit,
            success: Unit,
            failures: None,
            effects: Effects::new(),
            span: None,
            rules: vec![Rule::ordinary("condition")],
            param_spans: vec![],
        },
    );
    signatures.insert(
        "print".into(),
        Signature {
            target: Target::Host(Host::PrintInt),
            params: vec![(Int, Access::Value)],
            result: Unit,
            success: Unit,
            failures: None,
            effects: effects::console(),
            span: None,
            rules: vec![Rule::ordinary("value")],
            param_spans: vec![],
        },
    );
    signatures.insert(
        "read_stdin".into(),
        Signature {
            target: Target::Host(Host::ReadStdin),
            params: vec![],
            result: types.outcome(Text, crate::records::INPUT_SET),
            success: Text,
            failures: Some(crate::records::INPUT_SET),
            effects: effects::console(),
            span: None,
            rules: vec![],
            param_spans: vec![],
        },
    );
    for (name, host, success, effect, tag) in [
        (
            "std.fs.read",
            Host::ReadFile,
            Text,
            "FileSystem.Read",
            crate::records::FILE_TAG,
        ),
        (
            "std.fs.read_bytes",
            Host::ReadFileBytes,
            BufferByte,
            "FileSystem.Read",
            crate::records::FILE_TAG,
        ),
        (
            "std.net.request",
            Host::NetworkRequest,
            Text,
            "Network",
            crate::records::NETWORK_TAG,
        ),
    ] {
        let errors = tag as usize - 1;
        signatures.insert(
            name.into(),
            Signature {
                target: Target::Host(host),
                params: vec![(Text, Access::Value)],
                result: types.outcome(success, errors),
                success,
                failures: Some(errors),
                effects: Effects::from([effect.to_owned()]),
                span: None,
                rules: vec![Rule::ordinary(if name == "std.net.request" {
                    "key"
                } else {
                    "path"
                })],
                param_spans: vec![],
            },
        );
    }
    let file_errors = crate::records::FILE_TAG as usize - 1;
    signatures.insert(
        "std.fs.create".into(),
        Signature {
            target: Target::Host(Host::CreateFile),
            params: vec![(Text, Access::Value), (ViewByte, Access::Value)],
            result: types.outcome(Unit, file_errors),
            success: Unit,
            failures: Some(file_errors),
            effects: Effects::from(["FileSystem.Write".to_owned()]),
            span: None,
            rules: vec![Rule::ordinary("path"), Rule::named("data")],
            param_spans: vec![],
        },
    );
    signatures.insert(
        "String.contains?".into(),
        Signature {
            target: Target::TextCompare { exact: false },
            params: vec![(Text, Access::Value); 2],
            result: Bool,
            success: Bool,
            failures: None,
            effects: Effects::new(),
            span: None,
            rules: vec![Rule::default(), Rule::ordinary("pattern")],
            param_spans: vec![],
        },
    );
    text_collections(&mut signatures);
    for (index, record) in types.records.iter().take(module.records.len()).enumerate() {
        let span = module.records[index].name.span;
        if signatures.contains_key(&record.name) {
            return Err(span.issue(Code::DUPLICATE, format!("{} is reserved", record.name)));
        }
        signatures.insert(
            record.name.clone(),
            Signature {
                target: Target::Constructor,
                params: record
                    .fields
                    .iter()
                    .map(|field| (field.ty, Access::Value))
                    .collect(),
                result: Record(index),
                success: Record(index),
                failures: None,
                effects: Effects::new(),
                span: Some(span),
                rules: record
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, field)| Rule {
                        default: types.defaults.get(&(index, i)).cloned(),
                        ..Rule::named(&field.name)
                    })
                    .collect(),
                param_spans: module.records[index]
                    .fields
                    .iter()
                    .map(|field| field.name.span)
                    .collect(),
            },
        );
    }
    let mut lifted = closure::Lifted::new(module.functions.len());
    let mut substitutions = vec![];
    for (index, f) in module.functions.iter().enumerate() {
        if (f.requirement() || f.implementation.is_some()) && !f.generics.is_empty() {
            return Err(f
                .name
                .span
                .issue(Code::TYPE, "generic interface methods are unsupported"));
        }
        if let Some(owner) = &f.owner {
            types.check_method_owner(owner)?;
            let receiver = types.named(&owner.text);
            if !f.requirement() && receiver.is_none() {
                return Err(owner
                    .span
                    .issue(Code::UNKNOWN, format!("unknown type '{}'", owner.text)));
            }
            // Check the declaration once, including unused generic templates.
            // Type methods and explicit interface views have distinct receivers.
            if !f.type_method()
                && f.implementation.is_none()
                && let Some(Record(id)) = receiver
                && let Some(field) = types
                    .record_decl(id)
                    .fields
                    .iter()
                    .find(|field| field.name.text == f.name.text)
            {
                return Err(f
                    .name
                    .span
                    .issue(
                        Code::DUPLICATE,
                        format!(
                            "instance method '{}' conflicts with field '{}' on '{}'",
                            f.name.text, field.name.text, owner.text
                        ),
                    )
                    .note(field.name.span, "field declared here"));
            }
        }
        let mut sub = HashMap::new();
        for p in &f.generics {
            if !library::bundled(f)
                && (types.named(&p.text).is_some() || types.variants.contains_key(&p.text))
            {
                return Err(p
                    .span
                    .issue(Code::DUPLICATE, "type parameter shadows a declaration"));
            }
            let id = types.parameters.len();
            types.parameters.push(p.text.clone());
            if let Some(bound) = f.bounds.get(&p.text) {
                if !module.interfaces.iter().any(|i| i.name.text == bound.text) {
                    return Err(bound.span.issue(
                        Code::TYPE,
                        format!("expected interface bound, found '{}'", bound.text),
                    ));
                }
                types.bounds.insert(id, bound.text.clone());
                associated::opaque(&mut types, Parameter(id), bound)?;
            }
            sub.insert(p.text.clone(), Parameter(id));
        }
        associated::project(&types, f, &mut sub, f.name.span)?;
        if let Some(owner) = &f.owner {
            if f.requirement()
                && module
                    .interfaces
                    .iter()
                    .any(|v| v.name.text == owner.text && !v.has_layout(module))
            {
                let id = types.parameters.len();
                types.parameters.push("Self".into());
                let receiver = Parameter(id);
                associated::opaque(&mut types, receiver, owner)?;
                sub = associated::members(&types, receiver, &owner.text);
            } else if !f.requirement() {
                let expected = types
                    .record_template(&owner.text)
                    .map_or(0, |id| module.records[id].generics.len());
                if expected != f.owner_parameters {
                    return Err(owner.span.issue(
                        Code::ARITY,
                        format!(
                            "extend '{}' requires {expected} type parameter(s)",
                            owner.text
                        ),
                    ));
                }
                if expected > 0 {
                    generics::bind_owner(&mut types, f, &mut sub, owner.span)?;
                }
                let receiver = sub
                    .get("Self")
                    .copied()
                    .unwrap_or_else(|| types.named(&owner.text).unwrap());
                if let Some(view) = &f.implementation {
                    sub.extend(associated::members(&types, receiver, &view.text));
                }
                sub.insert("Self".into(), receiver);
            }
        }
        let declared = associated::effects(&mut types, f, &sub)?;
        effects::visible(module, &f.name, &declared)?;
        let signature = generics::signature(&mut types, f, index, &sub, declared)?;
        if !f.generics.is_empty() {
            let key = (index, f.generics.iter().map(|p| sub[&p.text]).collect());
            lifted.instantiated.insert(key, signature.clone());
        }
        substitutions.push(sub);
        if let Some(previous) = signatures.insert(key(f), signature) {
            let error = f.name.span.issue(
                Code::DUPLICATE,
                format!("duplicate function '{}'", f.name.text),
            );
            return Err(match previous.span {
                Some(first) => error.note(first, "first declared here"),
                None => f.name.span.issue(
                    Code::DUPLICATE,
                    format!("'{}' is a built-in function", f.name.text),
                ),
            });
        }
    }
    interfaces::validate(&mut types, &mut signatures, &mut lifted)?;
    domains::validators(&types, &signatures)?;
    for (name, (span, _)) in &types.constants {
        if signatures.contains_key(name) {
            return Err(span.issue(
                Code::DUPLICATE,
                format!("constant '{name}' conflicts with a function"),
            ));
        }
    }
    let mut functions = Vec::new();
    let mut first_error = None;
    for (index, f) in module.functions.iter().enumerate() {
        let sig = &signatures[&key(f)];
        let failures = sig
            .failures
            .map_or_else(Vec::new, |id| types.error_sets[id].clone());
        let allowed = if f.requirement() {
            types
                .aliases
                .implementation_limit(&f.owner.as_ref().unwrap().text, &sig.effects)
        } else {
            sig.effects.clone()
        };
        let mut checker = Checker::new(
            &mut types,
            &signatures,
            failures,
            allowed,
            &mut lifted,
            redundant.as_deref_mut(),
            sites.as_deref_mut().map(|s| (index, s)),
        );
        checker.substitutions = std::mem::take(&mut substitutions[index]);
        let dispatch;
        let f = if f.requirement() {
            dispatch = interfaces::dispatch(f, module, &signatures)?;
            &dispatch
        } else {
            f
        };
        let mut statements = vec![];
        let recover = extra
            .as_ref()
            .is_some_and(|d| d.len() + 1 < MAX_DIAGNOSTICS);
        match checker
            .function(f, sig, recover.then_some(&mut statements))
            .map_err(|e| e.enclosing(key(f), f.name.span))
        {
            Ok(function) => functions.push(function),
            Err(e) if sites.is_some() => {
                if first_error.is_none() {
                    first_error = Some(e);
                } else if let Some(errors) = extra.as_deref_mut()
                    && errors.len() + 1 < MAX_DIAGNOSTICS
                {
                    errors.push(e);
                }
                if let Some(errors) = extra.as_deref_mut() {
                    let room = MAX_DIAGNOSTICS - 1 - errors.len();
                    errors.extend(
                        statements
                            .into_iter()
                            .take(room)
                            .map(|e| e.enclosing(key(f), f.name.span)),
                    );
                }
            }
            Err(e) => return Err(e),
        }
    }
    if let Some(e) = first_error {
        return Err(e);
    }
    let mut specializations = lifted.witnesses.clone();
    while let Some(work) = lifted.queue.pop_front() {
        let f = &module.functions[work.decl];
        let sig = &work.signature;
        let Target::Function(id) = sig.target else {
            unreachable!()
        };
        let failures = sig
            .failures
            .map_or_else(Vec::new, |set| types.error_sets[set].clone());
        let mut checker = Checker::new(
            &mut types,
            &signatures,
            failures,
            sig.effects.clone(),
            &mut lifted,
            None,
            None,
        );
        checker.substitutions = work.sub;
        checker.specializing = true;
        let checked = checker
            .function(f, sig, None)
            .map_err(|e| e.enclosing(key(f), f.name.span))?;
        specializations.insert(id, work.decl);
        lifted.functions[id - lifted.base] = Some(checked);
    }
    functions.extend(
        lifted
            .functions
            .into_iter()
            .map(|f| f.expect("specialization queue drained")),
    );
    bounds::verify_calls(module, &mut functions, &lifted.witnesses)?;
    test_access::check(
        module,
        &mut functions,
        &specializations,
        sites.map(|s| &mut s.test_helpers),
    )?;
    costs::check(module, &mut functions, &specializations)?;
    let mut map_setters = BTreeSet::new();
    let mut library = BTreeMap::new();
    for (i, body) in functions.iter_mut().enumerate() {
        let decl = specializations.get(&i).copied().unwrap_or(i);
        if let Some(f) = module.functions.get(decl) {
            if decl != i && f.name.text == "$std.map.set!" {
                map_setters.insert(i);
            }
            if library::bundled(f)
                && let Some(op) = library::operation(&f.name.text)
            {
                library.insert(i, op);
            }
            body.no_alloc = !f.forbids.is_empty();
            body.published = module.visibility(f.name.span) != ast::Visibility::Private;
        }
    }
    let mut entry_errors = BTreeMap::new();
    if let Some(entry) = module.entry
        && let Some(set) = signatures[&key(&module.functions[entry])].failures
    {
        for &id in &types.error_sets[set] {
            for (name, tag) in &types.enums[id].variants {
                entry_errors.insert(*tag, name.clone());
            }
        }
    }
    let mut native_calls = BTreeMap::new();
    let mut hosts = std::collections::BTreeSet::new();
    let mut unicode = false;
    let mut graphemes = false;
    for f in &mut functions {
        for e in &mut f.body {
            e.visit_mut(&mut |expr| {
                graphemes |= expr.ty == Value(Graphemes);
                unicode |= matches!(expr.ty, Value(Scalars | Graphemes))
                    || matches!(
                        expr.kind,
                        Kind::Call {
                            target: Target::Collection(Collection::Words),
                            ..
                        }
                    );
                if let Kind::Call {
                    target: Target::Host(host),
                    ..
                } = expr.kind
                {
                    hosts.insert(host);
                } else if let Kind::Call {
                    target: Target::Function(i),
                    ..
                } = expr.kind
                    && let Some(binding) = module.functions.get(i).and_then(|f| f.binding)
                {
                    native_calls.entry(i).or_insert((binding, expr.span));
                } else if let Kind::Call {
                    target: Target::Json(_),
                    ..
                } = expr.kind
                {
                    hosts.insert(Host::Json);
                } else if let Kind::Call {
                    target: Target::Numeric(op),
                    ..
                } = expr.kind
                    && let Some(host) = op.host()
                {
                    hosts.insert(host);
                }
            });
        }
    }
    Ok(ir::Module {
        json_layouts: if hosts.contains(&Host::Json) {
            codec::layouts(&types, &functions, &map_setters)
        } else {
            Default::default()
        },
        deep: module.deep,
        parameters: types.parameters,
        elements: types.elements,
        map_setters,
        library,
        domains: types
            .domains
            .into_iter()
            .map(|d| ir::Refinement {
                name: d.name,
                base: d.base,
                bounds: d.bounds,
                nominal: d.nominal,
            })
            .collect(),
        variants: types
            .choices
            .into_iter()
            .map(|(id, c)| (id, c.starts))
            .collect(),
        native_calls,
        unicode,
        graphemes,
        specializations,
        hosts,
        records: types.records,
        enums: types.enums,
        outcomes: types.outcomes,
        error_sets: types.error_sets,
        functions,
        entry: module.entry,
        entry_errors,
    })
}

fn tail(block: &ir::Block) -> Ty {
    block.last().map_or(Value(Unit), |e| e.ty)
}

fn float_literal(span: Span, n: i64) -> Result<Expr> {
    let f = crate::numbers::exact_float(n).map_err(|_| {
        span.issue(
            Code::LITERAL,
            "integer literal cannot be represented exactly as Float",
        )
    })?;
    Ok(Expr::new(span, Value(Float), Kind::Float(f.to_bits())))
}

fn join(
    types: &Types,
    span: Span,
    a: (&ast::Block, &ir::Block),
    b: (&ast::Block, &ir::Block),
) -> Result<Ty> {
    match (tail(a.1), tail(b.1)) {
        (Never, t) | (t, Never) => Ok(t),
        (x, y) if x == y => Ok(x),
        (x, _) if b.0.is_empty() => Err(span.issue(
            Code::CONTROL,
            format!("an if producing {} requires else", types.describe(x)),
        )),
        (x, y) => Err(b
            .0
            .last()
            .unwrap()
            .span
            .issue(
                Code::TYPE,
                format!(
                    "incompatible branch results: {} and {}",
                    types.describe(x),
                    types.describe(y)
                ),
            )
            .with(json!({"expected":types.describe(x),"actual":types.describe(y)}))
            .note(
                a.0.last().unwrap().span,
                format!("this branch produces {}", types.describe(x)),
            )),
    }
}

#[derive(Clone, Copy)]
struct Local {
    slot: usize,
    declared: Span,
    mutable: bool,
}

struct LoopResult {
    expected: Option<Type>,
    first: Option<(Ty, Span)>,
}

impl LoopResult {
    fn hint(&self) -> Option<Type> {
        self.expected.or(match self.first {
            Some((Value(ty), _)) => Some(ty),
            _ => None,
        })
    }
}

struct Checker<'a, 'm> {
    substitutions: generics::Substitution,
    specializing: bool,
    library: bool,
    opaque_equality: Option<Type>,
    lifted: &'a mut closure::Lifted,
    closures: BTreeMap<usize, std::sync::Arc<closure::Closure>>,
    redundant: Option<&'a mut Vec<Span>>,
    sites: Option<(usize, &'a mut MethodSites)>,
    types: &'a mut Types<'m>,
    signatures: &'a Signatures,
    fails: Vec<usize>,
    effects: Effects,
    locals: Vec<Type>,
    writable: std::collections::BTreeSet<usize>,
    scalar_slots: usize,
    scopes: Scopes<Local>,
    constants: BTreeMap<usize, crate::constant::Constant>,
    loops: Vec<LoopResult>,
    active_writes: Vec<(Place, Span)>,
    active_reads: Vec<(Place, Span)>,
    pending: BTreeMap<usize, Span>,
    result_bindings: BTreeMap<usize, Span>,
    view_sources: BTreeMap<usize, Place>,
}

impl<'a, 'm> Checker<'a, 'm> {
    fn new(
        types: &'a mut Types<'m>,
        signatures: &'a Signatures,
        fails: Vec<usize>,
        effects: Effects,
        lifted: &'a mut closure::Lifted,
        redundant: Option<&'a mut Vec<Span>>,
        sites: Option<(usize, &'a mut MethodSites)>,
    ) -> Self {
        Self {
            substitutions: HashMap::new(),
            specializing: false,
            library: false,
            opaque_equality: None,
            lifted,
            closures: BTreeMap::new(),
            redundant,
            sites,
            types,
            signatures,
            fails,
            effects,
            locals: vec![],
            writable: Default::default(),
            scalar_slots: 1, // Wasm status register
            scopes: Scopes::default(),
            constants: BTreeMap::new(),
            loops: vec![],
            active_writes: vec![],
            active_reads: vec![],
            pending: BTreeMap::new(),
            result_bindings: BTreeMap::new(),
            view_sources: BTreeMap::new(),
        }
    }

    fn function(
        mut self,
        f: &ast::Function,
        sig: &Signature,
        diagnostics: Option<&mut Vec<crate::Diagnostic>>,
    ) -> Result<ir::Function> {
        self.library = library::bundled(f);
        // Search methods constrain the receiver's element, whether the
        // argument is one element or another array of the same type.
        if library::array_search(f).is_some()
            && let Some(ty @ Parameter(_)) = sig.params[0].0.array_element(&self.types.elements)
        {
            self.opaque_equality = Some(ty);
        }
        let result = sig.success;
        let mut mutable_params = vec![];
        for (param, &(ty, _)) in f.params.iter().zip(&sig.params) {
            if self.types.has_view(ty) && param.access != Access::Value {
                return Err(param
                    .name
                    .span
                    .issue(Code::BORROW, "a view parameter is always read-only"));
            }
            let slot = self.declare(&param.name, ty, param.access == Access::Mut)?;
            if param.access == Access::Mut {
                mutable_params.push(slot);
            }
        }
        let body = if f.requirement() || f.binding.is_some() {
            vec![Expr::new(f.name.span, Never, Kind::Unreachable)]
        } else {
            let body = self.body(&f.body, Some(result), diagnostics)?;
            self.finish()?;
            body
        };
        let ty = tail(&body);
        if ty != Never && !matches!(result, Outcome(_)) {
            self.require_handled(ty, f.body.last().unwrap().span)?;
        }
        if ty != Never && ty != Value(result) {
            return Err(f
                .body
                .last()
                .unwrap()
                .span
                .issue(
                    Code::TYPE,
                    format!(
                        "'{}' must return {}, found {}",
                        f.name.text,
                        self.types.label(result),
                        self.types.describe(ty)
                    ),
                )
                .with(json!({"expected":self.types.label(result),"actual":self.types.describe(ty)}))
                .note(f.name.span, "function declared here"));
        }
        Ok(ir::Function {
            allowed: self.effects,
            failures: sig.failures,
            published: false,
            no_alloc: false,
            effects: sig.effects.clone(),
            locals: self.locals,
            writable: self.writable,
            result_bindings: self.result_bindings,
            view_sources: self.view_sources,
            params: f.params.iter().map(|p| p.access).collect(),
            mutable_params,
            direct_params: Default::default(),
            shared_params: Default::default(),
            drops: vec![],
            result,
            fails: !self.fails.is_empty(),
            body,
        })
    }

    // Wasmi represents local indices with signed 16-bit registers and
    // reserves the top index. Include lowering temporaries in this count.
    fn reserve_slots(&mut self, count: usize, at: Span) -> Result<()> {
        self.scalar_slots += count;
        if self.scalar_slots > 32766 {
            return Err(at.issue(
                Code::LIMIT,
                "function exceeds the Wasm host limit of 32766 scalar slots",
            ));
        }
        Ok(())
    }

    fn declare(&mut self, name: &Name, ty: Type, mutable: bool) -> Result<usize> {
        if mutable && self.types.has_view(ty) {
            return Err(name
                .span
                .issue(Code::BORROW, "borrowed views are immutable"));
        }
        if !self.library
            && let Some((original, _)) = self.types.constants.get(&name.text)
        {
            return Err(name
                .span
                .issue(Code::DUPLICATE, "binding shadows a constant")
                .note(*original, "constant declared here"));
        }
        if self.types.variants.contains_key(&name.text)
            || self.types.constructors.contains_key(&name.text)
        {
            return Err(name.span.issue(
                Code::DUPLICATE,
                format!("'{}' is an enum variant", name.text),
            ));
        }
        if let Some(original) = self.scopes.lookup(name) {
            return Err(name
                .span
                .issue(
                    Code::DUPLICATE,
                    format!("duplicate binding '{}'", name.text),
                )
                .note(original.declared, "already bound here"));
        }
        let slot = self.locals.len();
        if matches!(ty, Outcome(_)) {
            if mutable {
                return Err(name
                    .span
                    .issue(Code::MUTATION, "Result bindings must be immutable"));
            }
            self.pending.insert(slot, name.span);
        }
        self.reserve_slots(self.types.width(ty), name.span)?;
        self.locals.push(ty);
        if mutable {
            self.writable.insert(slot);
        }
        self.scopes.insert(
            name,
            Local {
                slot,
                declared: name.span,
                mutable,
            },
        );
        Ok(slot)
    }

    fn block(&mut self, source: &ast::Block) -> Result<ir::Block> {
        self.block_hint(source, None)
    }
    fn block_hint(&mut self, source: &ast::Block, hint: Option<Type>) -> Result<ir::Block> {
        self.body(source, hint, None)
    }

    /// Only a complete body enters PIL. A diagnostic pass can resume at
    /// function-level statement boundaries, after unwinding nested loans
    /// and scopes. Never invent a type for a failed declaration.
    fn body(
        &mut self,
        source: &ast::Block,
        hint: Option<Type>,
        mut extra: Option<&mut Vec<crate::Diagnostic>>,
    ) -> Result<ir::Block> {
        self.scopes.enter();
        let depth = self.scopes.depth();
        let mut body = vec![];
        let mut first = None;
        let mut missing = std::collections::HashSet::new();
        for (index, line) in source.iter().enumerate() {
            if tail(&body) == Never {
                first.get_or_insert_with(|| {
                    line.span
                        .issue(Code::CONTROL, "unreachable after unconditional exit")
                });
                break;
            }
            let mut dependent = false;
            if !missing.is_empty() {
                line.visit(&mut |expr| match &expr.kind {
                    ast::Kind::Name(n)
                    | ast::Kind::Call {
                        name: n,
                        receiver: None,
                        ..
                    } => dependent |= missing.contains(&n.text),
                    _ => {}
                });
            }
            if !dependent {
                let last = index + 1 == source.len();
                let checked = self
                    .expr_hint(line, if last { hint } else { None })
                    .and_then(|expr| {
                        if !last {
                            self.require_consumed(expr.ty, line.span)?;
                        }
                        Ok(expr)
                    });
                match checked {
                    Ok(expr) => {
                        body.push(expr);
                        continue;
                    }
                    Err(e) => {
                        let Some(errors) = extra.as_deref_mut() else {
                            return Err(e);
                        };
                        if first.is_some() {
                            errors.push(e);
                        } else {
                            first = Some(e);
                        }
                        if errors.len() + 1 >= MAX_DIAGNOSTICS {
                            break;
                        }
                        self.scopes.unwind(depth);
                        self.loops.clear();
                        self.active_reads.clear();
                        self.active_writes.clear();
                    }
                }
            }
            if let ast::Kind::Assign { mode, target, .. } = &line.kind
                && let Some(n) = self.scopes.declaration(*mode, target)
            {
                missing.insert(n.text.clone());
            }
        }
        self.scopes.leave();
        first.map_or(Ok(body), Err)
    }

    fn unhandled(&self, id: usize, at: Span, message: String) -> crate::Diagnostic {
        let errors = &self.types.error_sets[self.types.outcomes[id].errors];
        at.unhandled_result(message, errors, &self.fails, &self.types.enums)
    }

    fn finish(&self) -> Result<()> {
        if let Some((&slot, &span)) = self.pending.first_key_value() {
            let Outcome(id) = self.locals[slot] else {
                unreachable!("only results are pending");
            };
            return Err(self.unhandled(
                id,
                span,
                format!(
                    "unhandled {}: this result is never used",
                    self.types.label(self.locals[slot])
                ),
            ));
        }
        Ok(())
    }

    fn require_consumed(&self, ty: Ty, span: Span) -> Result<()> {
        self.require_handled(ty, span)?;
        if !matches!(ty, Never | Value(Unit)) {
            let name = self.types.describe(ty);
            return Err(span
                .issue(
                    Code::UNUSED_VALUE,
                    format!("unused {name} value: consume it or use 'discard'"),
                )
                .with(json!({"actual":name,"reviewOptions":["useValue","discard"]})));
        }
        Ok(())
    }

    fn unhandled_value(&self, id: usize, span: Span) -> crate::Diagnostic {
        self.unhandled(
            id,
            span,
            format!(
                "unhandled {}: match it, propagate with try or pass it as a Result",
                self.types.label(Outcome(id))
            ),
        )
    }

    fn require_handled(&self, ty: Ty, span: Span) -> Result<()> {
        if let Value(Outcome(id)) = ty {
            return Err(self.unhandled_value(id, span));
        }
        Ok(())
    }

    // The call itself succeeded. Attribute failures to handle its result
    // only when the original source expression is still a direct call.
    fn describe_result(
        &self,
        source: &ast::Expr,
        result: &Expr,
        issue: crate::Diagnostic,
    ) -> crate::Diagnostic {
        let ast::Kind::Call { receiver, name, .. } = &source.kind else {
            return issue;
        };
        if receiver.is_none()
            && self.scopes.lookup(name).is_none()
            && (name.text.starts_with("std.") || self.signatures.contains_key(&name.text))
        {
            return crate::project::call_diagnostic(issue, &name.text, None);
        }
        if receiver
            .as_deref()
            .is_some_and(|r| self.static_owner(r).is_none())
            && let Kind::Call { args, .. } = &result.kind
            && let Some(Value(ty)) = args.first().map(|v| v.ty)
            && let Some(owner) = self.builtin_owner(ty)
        {
            return crate::project::call_diagnostic(
                issue,
                &name.text,
                Some((owner, ty.byte_storage())),
            );
        }
        issue
    }

    fn value(&mut self, source: &ast::Expr) -> Result<Expr> {
        let expr = self.expr(source)?;
        self.require_handled(expr.ty, source.span)
            .map_err(|issue| self.describe_result(source, &expr, issue))?;
        Ok(expr)
    }

    fn mismatch(&self, span: Span, ty: Type, actual: Ty) -> crate::Diagnostic {
        let expected = self.types.label(ty);
        let actual = self.types.describe(actual);
        span.issue(Code::TYPE, format!("expected {expected}, found {actual}"))
            .with(json!({"expected":expected,"actual":actual}))
    }

    fn expect(&mut self, source: &ast::Expr, ty: Type) -> Result<Expr> {
        let expr = self.expr_hint(source, Some(ty))?;
        if !matches!(ty, Outcome(_)) {
            self.require_handled(expr.ty, source.span)
                .map_err(|issue| self.describe_result(source, &expr, issue))?;
        }
        if expr.ty != Value(ty) {
            return Err(self.mismatch(source.span, ty, expr.ty));
        }
        Ok(expr)
    }

    fn propagate(&self, span: Span, errors: &[usize]) -> Result<()> {
        let missing = errors
            .iter()
            .filter(|id| !self.fails.contains(id))
            .map(|&id| self.types.enums[id].name.as_str())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(span.issue(Code::PROPAGATION, format!("propagation requires 'fails {}' on a named function or local handling with match",missing.join(", ")))
                .with(json!({"missingFailures":missing,"reviewOptions":["match","reviewFailures"]})));
        }
        Ok(())
    }

    fn loop_control(&mut self, span: Span, control: &ast::Loop) -> Result<ir::Loop> {
        Ok(match control {
            ast::Loop::Forever => ir::Loop::Forever,
            ast::Loop::While(test) => ir::Loop::While(Box::new(self.expect(test, Bool)?)),
            ast::Loop::For(name, source) => {
                let mut array = self.value(source)?;
                if let Value(Record(id)) = array.ty
                    && self.types.maps.contains_key(&id)
                {
                    let column = self.types.records[id].fields[0].ty;
                    array = self.project(array, source.span, column, 0, None)?;
                }
                let Value(ty) = array.ty else {
                    return Err(source.span.issue(Code::TYPE, "expected a collection"));
                };
                let item = if matches!(ty, Scalars | Graphemes) {
                    Text
                } else {
                    ty.row_element(&self.types.elements).ok_or_else(|| {
                        source.span.issue(
                            Code::TYPE,
                            "expected Array, Buffer, Map or an iterable view",
                        )
                    })?
                };
                if matches!(ty, OwnedArray(_)) {
                    return Err(source.span.issue(
                        Code::TAKE,
                        "iteration would copy an exclusive element, use pop!() to transfer it",
                    ));
                }
                if ty.view() {
                    self.lock_view(&array, source.span)?;
                } else if ty.exclusive() && matches!(array.kind, Kind::Get(_)) {
                    self.shared(&mut array, source.span)?;
                }
                self.reserve_slots(2, span)?; // Iteration cursor and end
                let slot = self.declare(name, item, false)?;
                ir::Loop::For(slot, Box::new(array))
            }
        })
    }

    fn loop_expr(
        &mut self,
        span: Span,
        control: &ast::Loop,
        body: &ast::Block,
        otherwise: &ast::Block,
        hint: Option<Type>,
    ) -> Result<Expr> {
        self.scopes.enter();
        let reads = self.active_reads.len();
        let control = self.loop_control(span, control)?;
        self.loops.push(LoopResult {
            expected: hint,
            first: None,
        });
        let last = body.last().unwrap().span;
        let body = self.block(body)?;
        self.require_consumed(tail(&body), last)?;
        let exit = self.loops.pop().unwrap();
        self.active_reads.truncate(reads);
        self.scopes.leave();
        // A break in the natural exit belongs to the enclosing loop.
        let fallback = self.block_hint(otherwise, exit.hint())?;
        let natural = if matches!(control, ir::Loop::Forever) {
            Never
        } else {
            tail(&fallback)
        };
        let ty = if let Some((ty, at)) = exit.first {
            if ty != natural && natural != Never {
                if otherwise.is_empty() {
                    return Err(at
                        .issue(
                            Code::CONTROL,
                            "break with a value requires an else branch for natural completion",
                        )
                        .note(span, "loop starts here"));
                }
                return Err(otherwise
                    .last()
                    .unwrap()
                    .span
                    .issue(
                        Code::TYPE,
                        format!(
                            "incompatible loop results: {} and {}",
                            self.types.describe(ty),
                            self.types.describe(natural)
                        ),
                    )
                    .note(at, "break result here"));
            }
            ty
        } else {
            natural
        };
        Ok(Expr {
            span,
            ty,
            kind: Kind::Loop {
                control,
                body,
                otherwise: fallback,
            },
        })
    }

    fn writable(&self, value: &Expr, at: Span) -> Result<Place> {
        let Kind::Get(place) = value.kind else {
            return Err(at.issue(Code::MUTATION, "mut requires a writable binding or field"));
        };
        self.unlocked(place.slot, at)?;
        let local = self.scopes.values().find(|l| l.slot == place.slot).unwrap();
        if !local.mutable {
            return Err(at
                .issue(
                    Code::MUTATION,
                    "cannot assign to immutable binding or pass it as mut",
                )
                .note(local.declared, "immutable binding declared here"));
        }
        if let Some(declaration) = place.immutable {
            return Err(at
                .issue(Code::MUTATION, "cannot write through an immutable field")
                .note(declaration, "immutable field declared here"));
        }
        self.check_overlap(place, at)?;
        Ok(place)
    }

    fn unlocked(&self, slot: usize, at: Span) -> Result<()> {
        if let Some((_, first)) = self.active_reads.iter().find(|(p, _)| p.slot == slot) {
            return Err(at
                .issue(Code::BORROW, "cannot change or move a borrowed value")
                .note(*first, "shared borrow starts here"));
        }
        Ok(())
    }

    fn origin(&self, expr: &Expr) -> Result<Place> {
        match &expr.kind {
            Kind::Get(p) | Kind::Borrow(p) => Ok(*self.view_sources.get(&p.slot).unwrap_or(p)),
            Kind::Try(inner) => self.origin(inner),
            Kind::Sequence(body) => self.origin(body.last().unwrap()),
            Kind::Call {
                target: Target::Collection(Collection::View | Collection::Slice),
                args,
                ..
            } => self.origin(&args[0]),
            _ => Err(expr.span.issue(
                Code::ESCAPE,
                "a view requires a single named source in this scope",
            )),
        }
    }

    fn lock_view(&mut self, value: &Expr, at: Span) -> Result<()> {
        let place = self.origin(value)?;
        self.lock(place, at)
    }

    fn lock(&mut self, place: Place, at: Span) -> Result<()> {
        if let Some((_, first)) = self
            .active_writes
            .iter()
            .find(|(p, _)| p.slot == place.slot)
        {
            return Err(at
                .issue(Code::BORROW, "cannot borrow a mutable argument")
                .note(*first, "mutable argument here"));
        }
        self.active_reads.push((place, at));
        Ok(())
    }

    fn shared(&mut self, value: &mut Expr, at: Span) -> Result<()> {
        let Kind::Get(place) = value.kind else {
            return Err(at.issue(Code::BORROW, "borrow requires a named value"));
        };
        self.lock(place, at)?;
        value.kind = Kind::Borrow(place);
        Ok(())
    }

    fn check_overlap(&self, place: Place, at: Span) -> Result<()> {
        for &(other, first) in &self.active_writes {
            if other.slot == place.slot
                && place.offset < other.offset + self.types.width(other.ty).max(1)
                && other.offset < place.offset + self.types.width(place.ty).max(1)
            {
                return Err(at
                    .issue(Code::MUTATION, "overlapping mutable arguments")
                    .note(first, "first mutable argument here"));
            }
        }
        Ok(())
    }

    fn borrow(&mut self, value: &Expr, at: Span) -> Result<()> {
        let place = self.writable(value, at)?;
        self.active_writes.push((place, at));
        Ok(())
    }

    fn redundant_marker(&mut self, name: &Name, at: Span) -> Result<()> {
        if let Some(edits) = &mut self.redundant {
            edits.push(at);
            return Ok(());
        }
        Err(at.issue(
            Code::PURE,
            format!("pure call to '{}' cannot use do", name.text),
        ))
    }

    // Keep error construction outside the stack frames retained while
    // recursively checking receivers and arguments.
    fn call_effects(
        &mut self,
        sig: &Signature,
        key: &str,
        name: &Name,
        site: Span,
        marker: Option<Span>,
        chain_end: Option<usize>,
    ) -> Result<()> {
        let missing = |allowed: &Effects| {
            effects::display(&sig.effects.difference(allowed).cloned().collect())
        };
        match (!sig.effects.is_empty(), marker) {
            (true, None) => {
                let mut issue = site
                    .issue(Code::MARKER, format!("call to '{}' requires do", name.text))
                    .with(json!({"requiredEffects":effects::display(&sig.effects)}))
                    .suggest_marker(chain_end);
                if !sig.effects.is_subset(&self.effects) {
                    issue = issue
                        .field("callerEffects", json!(effects::display(&self.effects)))
                        .field("missingEffects", json!(missing(&self.effects)));
                }
                return Err(issue);
            }
            // A marker checked in the generic declaration stays valid
            // when its associated effect set specializes to the empty set.
            (false, Some(_)) if self.specializing => {}
            (false, Some(at)) => self.redundant_marker(name, at)?,
            _ => {}
        }
        if !sig.effects.is_subset(&self.effects) {
            let missing = missing(&self.effects).into_iter().collect::<Vec<_>>();
            let mut issue = name
                .span
                .issue(
                    Code::EFFECT,
                    format!(
                        "call to '{}' requires 'uses {}' on the enclosing function",
                        name.text,
                        missing.join(", ")
                    ),
                )
                .with(json!({"requiredEffects":effects::display(&sig.effects),"missingEffects":missing,"callerEffects":effects::display(&self.effects),"callee":key,"reviewOptions":["reviewCall","reviewEffects"]}));
            if let Some(at) = sig.span {
                issue = issue.note(at, "effectful function declared here");
            }
            return Err(issue);
        }
        Ok(())
    }

    fn argument_access<'arg>(
        &self,
        arg: &'arg ast::Argument,
        access: Access,
        i: usize,
    ) -> Result<&'arg ast::Expr> {
        let mutable = access == Access::Mut;
        let taking = matches!(arg.value.kind, ast::Kind::Take(_));
        if taking != (access == Access::Take) {
            let message = if taking {
                "unexpected take on a non-consuming argument"
            } else {
                "consuming argument requires take"
            };
            return Err(arg.value.span.issue(Code::TAKE, message));
        }
        if mutable != arg.marker.is_some() {
            let msg = if mutable {
                "mutable argument requires mut"
            } else {
                "unexpected mut on a value argument"
            };
            let mut issue = arg
                .marker
                .unwrap_or(arg.value.span)
                .issue(Code::MUTATION, msg)
                .with(json!({"argument":i,"requiredAccess":if mutable {"mut"}else{"value"}}));
            if mutable
                && let ast::Kind::Name(name) = &arg.value.kind
                && let Some(local) = self.scopes.lookup(name)
            {
                if local.mutable {
                    issue = issue.suggest_mut(arg.start);
                } else {
                    issue = issue.note(local.declared, "immutable binding declared here");
                }
            }
            return Err(issue);
        }
        // A consuming position owns a newly produced value immediately. Keep
        // the transfer expression for a place so the move and loan checks
        // still run. A partial place and a second marker remain invalid.
        if let ast::Kind::Take(inner) = &arg.value.kind {
            match &inner.kind {
                ast::Kind::Name(n) if self.scopes.lookup(n).is_some() => {}
                ast::Kind::Field(..) | ast::Kind::Take(_) => {}
                _ => return Ok(inner),
            }
        }
        Ok(&arg.value)
    }

    fn static_owner(&self, source: &ast::Expr) -> Option<Type> {
        match &source.kind {
            ast::Kind::Name(n) if self.scopes.lookup(n).is_none() => self
                .substitutions
                .get(&n.text)
                .copied()
                .or_else(|| self.types.named(&n.text)),
            _ => None,
        }
    }

    fn call_key(
        &mut self,
        receiver: Option<&ast::Expr>,
        name: &Name,
        args: &[ast::Argument],
        site: Span,
        values: &mut Vec<Expr>,
    ) -> Result<String> {
        Ok(if let Some(source) = receiver {
            let static_owner = self.static_owner(source);
            let mut receiver = if static_owner.is_none() {
                Some(self.expr(source).map_err(|issue| {
                    if issue.code == Code::UNKNOWN
                        && let ast::Kind::Name(module) = &source.kind
                    {
                        crate::project::import_candidate(
                            issue,
                            Some(&module.text),
                            &name.text,
                            "function",
                        )
                    } else {
                        issue
                    }
                })?)
            } else {
                None
            };
            let Some(ty) = static_owner.or_else(|| match receiver.as_ref()?.ty {
                Value(t) => Some(t),
                Never => None,
            }) else {
                return Err(source.span.issue(Code::TYPE, "missing receiver value"));
            };
            let mut key = self.selected_method(ty, name);
            if args.last().is_some_and(|arg| arg.range_end) {
                key.push_str("..");
            }
            if let Some((caller, sites)) = &mut self.sites
                && let Some(sig) = self.signatures.get(&key)
                && let Target::Function(target) = sig.target
            {
                sites.declarations.push(MethodSite {
                    caller: *caller,
                    target: self
                        .lifted
                        .witnesses
                        .get(&target)
                        .copied()
                        .unwrap_or(target),
                    span: site,
                });
            }
            let type_method = self.signatures.get(&key).is_some_and(|s| {
                matches!(s.target, Target::Function(i) if self.types.source.functions[*self.lifted.witnesses.get(&i).unwrap_or(&i)].type_method())
            });
            if static_owner.is_some() != type_method && self.signatures.contains_key(&key) {
                let expected = if type_method { "a type" } else { "an instance" };
                return Err(name.span.issue(
                    Code::TYPE,
                    format!("'{key}' requires {expected} as receiver"),
                ));
            }
            let Some(mut value) = receiver.take() else {
                return Ok(key);
            };
            if let Some(info) = self.builtin_site(ty, name, &value)
                && let Some(sites) = self.sites.as_mut().and_then(|(_, s)| s.builtins.as_mut())
            {
                sites.push(info);
            }
            // Resolve unfinished members for completion, but leave every
            // Result receiver to the predicate check before ordinary calls.
            if matches!(ty, Outcome(_)) {
                values.push(value);
                return Ok(key);
            }
            if name.text.ends_with('!') {
                self.borrow(&value, source.span)?;
                if ty.exclusive() {
                    value.kind = Kind::Borrow(self.active_writes.last().unwrap().0);
                }
            } else if ty.view() {
                self.lock_view(&value, source.span)?;
            } else if ty == Text && matches!(name.text.as_str(), "bytes" | "graphemes" | "scalars")
            {
                if matches!(value.kind, Kind::Get(_)) {
                    self.shared(&mut value, source.span)?;
                } else {
                    let temp = self.temporary(Text, source.span)?;
                    let set = Expr::new(source.span, Value(Unit), Kind::Set(temp, Box::new(value)));
                    let loan = Expr::new(source.span, Value(Text), Kind::Borrow(temp));
                    value = Expr::new(source.span, Value(Text), Kind::Sequence(vec![set, loan]));
                }
            } else if name.text == "view" && ty.row_element(&self.types.elements).is_some() {
                if !matches!(value.kind, Kind::Get(_)) {
                    return Err(source.span.issue(
                        Code::ESCAPE,
                        "cannot borrow a temporary collection, bind it first",
                    ));
                }
                self.shared(&mut value, source.span)?;
            } else if ty.exclusive() && matches!(value.kind, Kind::Get(_)) {
                self.shared(&mut value, source.span)?;
            }
            values.push(value);
            key
        } else if self.library
            && let Some(key) = library::intrinsic(&name.text)
        {
            key.to_owned()
        } else {
            name.text.clone()
        })
    }

    fn print_argument(&mut self, source: &ast::Expr) -> Result<(Host, Expr)> {
        let value = self.value(source)?;
        let mut value = self.base_value(value);
        let host = match value.ty {
            Value(Int) => Host::PrintInt,
            Value(Float) => Host::PrintFloat,
            Value(Decimal) => Host::PrintDecimal,
            Value(Text) => Host::PrintText,
            Value(Bool) => {
                // The condition evaluates the operand once. Both branches are static strings.
                let span = value.span;
                let literal = |s: &str| vec![Expr::new(span, Value(Text), Kind::Text(s.into()))];
                value = Expr::new(
                    span,
                    Value(Text),
                    Kind::If {
                        condition: Box::new(value),
                        then: literal("true"),
                        otherwise: literal("false"),
                    },
                );
                Host::PrintText
            }
            other => {
                let expected = "Int, Float, Decimal, Bool or String";
                let actual = self.types.describe(other);
                return Err(source
                    .span
                    .issue(Code::TYPE, format!("expected {expected}, found {actual}"))
                    .with(json!({"expected":expected,"actual":actual})));
            }
        };
        Ok((host, value))
    }

    fn call(&mut self, source: &ast::Expr, hint: Option<Type>) -> Result<Expr> {
        let ast::Kind::Call {
            receiver,
            name,
            marker,
            chain_end,
            args,
            type_args,
            ..
        } = &source.kind
        else {
            unreachable!()
        };
        let (site, receiver, marker, chain_end) =
            (source.span, receiver.as_deref(), *marker, *chain_end);
        let before = self.active_writes.len();
        let reads = self.active_reads.len();
        let mut values = Vec::new();
        if receiver.is_none()
            && matches!(name.text.as_str(), "Array" | "Buffer")
            && matches!(args.len(), 1 | 2)
        {
            if let Some(at) = marker {
                return Err(at.issue(Code::PURE, "collection construction is pure"));
            }
            if let [arg] = args.as_slice()
                && (name.text == "Buffer" || arg.label.as_ref().is_none_or(|l| l.text == "buffer"))
            {
                return self.transfer_collection(name, type_args, arg, hint, site);
            }
            return self.sized_collection(name, type_args, args, hint, site);
        }
        if name.text == "Array" && receiver.is_none() && args.is_empty() {
            if let Some(at) = marker {
                return Err(at.issue(Code::PURE, "Array construction is pure"));
            }
            let ty = if type_args.is_empty() {
                hint
            } else {
                Some(self.types.substitute(
                    &ast::Type::Applied(name.clone(), type_args.clone()),
                    &self.substitutions,
                )?)
            };
            return self.array_elements(site, &[], ty);
        }
        if name.text == "Map" && receiver.is_none() {
            if let Some(at) = marker {
                return Err(at.issue(Code::PURE, "Map construction is pure"));
            }
            if !args.is_empty() {
                return Err(site.issue(Code::ARITY, "Map construction takes no arguments"));
            }
            let ty = if type_args.is_empty() {
                let Some(t) =
                    hint.filter(|ty| matches!(ty, Record(id) if self.types.maps.contains_key(id)))
                else {
                    return Err(
                        site.issue(Code::TYPE, "Map requires type arguments or a typed context")
                    );
                };
                t
            } else {
                self.types.substitute(
                    &ast::Type::Applied(name.clone(), type_args.clone()),
                    &self.substitutions,
                )?
            };
            return self.empty_map(site, ty);
        }
        if self.library && receiver.is_none() && name.text == "invariant_failed" && args.is_empty()
        {
            return Ok(Expr::new(site, Never, Kind::Unreachable));
        }
        // A bundled helper call cannot name an application constructor.
        let constructor =
            if receiver.is_none() && (!self.library || library::intrinsic(&name.text).is_none()) {
                self.types.named(&name.text)
            } else {
                None
            };
        let key = if let Some(Record(id)) = constructor {
            let key = self
                .types
                .record_args
                .get(&id)
                .map_or(id, |(template, _)| *template);
            self.types.records[key].name.clone()
        } else {
            self.call_key(receiver, name, args, site, &mut values)?
        };
        let type_args = type_args.as_slice();
        let receiver_type = values.first().map(|v| v.ty);
        let describe = |checker: &Self, issue| {
            if receiver.is_none() && checker.scopes.lookup(name).is_some() {
                return issue;
            }
            let owner = match receiver_type {
                Some(Value(ty)) => checker
                    .builtin_owner(ty)
                    .map(|owner| (owner, ty.byte_storage())),
                _ => None,
            };
            crate::project::call_diagnostic(issue, &key, owner)
        };
        if let Some(ty @ Domain { .. }) = constructor {
            if let Some(at) = marker {
                return Err(at.issue(Code::PURE, "domain construction is pure"));
            }
            if !type_args.is_empty() {
                return Err(site.issue(Code::ARITY, "a domain constructor takes no type arguments"));
            }
            return self.construct_domain(name, ty, args);
        }
        if key == "Decimal.divide" {
            if let Some(at) = marker {
                self.redundant_marker(name, at)?;
            }
            if !type_args.is_empty() {
                return Err(site.issue(Code::ARITY, "Decimal.divide accepts no type arguments"));
            }
            return self.divide(site, values.pop().unwrap(), args);
        }
        if let Some(source) = receiver
            && let Some(Value(Outcome(id))) = values.first().map(|v| v.ty)
        {
            let ok = match name.text.as_str() {
                "ok?" => true,
                "err?" => false,
                _ => {
                    return Err(self.describe_result(
                        source,
                        &values[0],
                        self.unhandled_value(id, source.span),
                    ));
                }
            };
            if let Some(at) = marker {
                self.redundant_marker(name, at)
                    .map_err(|issue| describe(self, issue))?;
            }
            if !type_args.is_empty() {
                return Err(describe(
                    self,
                    site.issue(Code::ARITY, "Result predicates accept no type arguments"),
                ));
            }
            if !args.is_empty() {
                return Err(describe(
                    self,
                    argument_count_error(name.span, &key, 0, args.len()),
                ));
            }
            return self.result_predicate(id, values.pop().unwrap(), site, ok);
        }
        if name.text == "require"
            && let Some(v) = values.first()
            && let Value(Choice(id)) = v.ty
            && self.types.choices[&id].template == crate::records::OPTION
        {
            if let Some(at) = marker {
                self.redundant_marker(name, at)
                    .map_err(|issue| describe(self, issue))?;
            }
            if !type_args.is_empty() {
                return Err(describe(
                    self,
                    site.issue(Code::ARITY, "Option.require accepts no type arguments"),
                ));
            }
            let [arg] = args.as_slice() else {
                return Err(describe(
                    self,
                    argument_count_error(name.span, "Option.require", 1, args.len()),
                ));
            };
            let payload = self.types.choices[&id].args[0];
            return self
                .require(site, payload, values.pop().unwrap(), arg)
                .map_err(|issue| {
                    if issue.code == Code::LABEL
                        && arg.label.as_ref().is_some_and(|n| n.span == issue.span)
                        || issue.code == Code::TYPE && issue.span == arg.value.span
                    {
                        describe(self, issue)
                    } else {
                        issue
                    }
                });
        }
        let closure = if receiver.is_none() {
            self.local_closure(name)?
        } else {
            None
        };
        let intrinsic = match values.first().map(|v| v.ty) {
            Some(Value(ty)) => self.collection_method(ty, name, key.ends_with(".."))?,
            None if key == "std.io.read_line" => {
                let success =
                    self.types
                        .instantiate(crate::records::OPTION, vec![Text], name.span)?;
                Some(Signature {
                    target: Target::Host(Host::ReadLine),
                    params: vec![],
                    result: self.types.outcome(success, crate::records::INPUT_SET),
                    success,
                    failures: Some(crate::records::INPUT_SET),
                    effects: effects::console(),
                    span: None,
                    rules: vec![],
                    param_spans: vec![],
                })
            }
            _ => None,
        };
        let codec_sig = self.codec_method(receiver, name, &values)?;
        let sig = if let Some(c) = &closure {
            for &place in &c.captures {
                values.push(Expr::new(name.span, Value(place.ty), Kind::Get(place)));
            }
            Some(c.signature.as_ref())
        } else {
            codec_sig
                .as_ref()
                .or(intrinsic.as_ref())
                .or_else(|| self.signatures.get(&key))
        };
        let Some(sig) = sig else {
            if let Some(Expr { ty: Value(ty), .. }) = values.first() {
                let views = self.view_candidates(*ty, name);
                if !views.is_empty() {
                    let options = views
                        .iter()
                        .map(|s| format!("as {s}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(name.span.issue(Code::UNKNOWN,
                        format!("unknown ordinary method '{key}', select an interface view with {options}"))
                        .with(json!({"interfaceCandidates":views})));
                }
            }
            let category = if receiver.is_some() {
                "method"
            } else {
                "function"
            };
            let mut issue = name
                .span
                .issue(Code::UNKNOWN, format!("unknown {category} '{key}'"));
            if receiver.is_none() {
                issue = crate::project::import_candidate(issue, None, &key, "function");
            } else if let Some(Value(ty)) = receiver_type
                && let Some(owner) = self.builtin_owner(ty)
            {
                issue = issue.field("catalogFilter", owner);
                if ty == Text && name.text == "length" {
                    issue.message += ". Choose a unit with bytes().length(), scalars().count() or graphemes().count()";
                }
            }
            return Err(issue);
        };
        if let (Target::Constructor, Record(id)) = (sig.target, sig.result) {
            self.call_effects(sig, &key, name, site, marker, chain_end)?;
            return self.construct(id, sig, source, hint);
        }
        // The SDK's generic parameters belong to the receiver. Reject
        // explicit arguments before checking the helper's private arity.
        if receiver.is_some() && intrinsic.is_some() && !type_args.is_empty() {
            return Err(describe(
                self,
                site.issue(
                    Code::ARITY,
                    "collection methods infer their types from the receiver",
                )
                .with(json!({"expected": 0, "actual": type_args.len()})),
            ));
        }
        let mut generic = self
            .application(sig, receiver, type_args, site)
            .map_err(|issue| {
                if issue.code == Code::ARITY {
                    describe(self, issue)
                } else {
                    issue
                }
            })?;
        if let Some(app) = &mut generic
            && let Some(Value(receiver)) = values.first().map(|v| v.ty)
        {
            app.receiver(self, receiver, site)?;
        }
        let params = &sig.params[values.len()..];
        let plan = sig
            .bind(values.len(), args, name, &key)
            .map_err(|issue| describe(self, issue))?;
        if generic.is_none() {
            self.call_effects(sig, &key, name, site, marker, chain_end)
                .map_err(|issue| describe(self, issue))?;
        }
        let mut target = sig.target;
        let receiver_count = values.len();
        for (i, (item, &(ty, access))) in plan.zip(params).enumerate() {
            let (index, arg) = match item {
                Input::Default(default) => {
                    let mut value = default.literal(name.span);
                    value.ty = Value(ty);
                    values.push(value);
                    continue;
                }
                Input::Supplied(index, arg) => (index, arg),
            };
            let parameter = |issue: crate::Diagnostic| match sig.param_spans.get(i + receiver_count)
            {
                Some(&at) => issue.note(at, "parameter declared here"),
                None => issue,
            };
            let input = self
                .argument_access(arg, access, index)
                .map_err(|issue| describe(self, parameter(issue)))?;
            if matches!(target, Target::Host(Host::PrintInt)) {
                let (host, value) = self.print_argument(&arg.value).map_err(|issue| {
                    if issue.code == Code::TYPE && issue.span == arg.value.span {
                        describe(self, issue)
                    } else {
                        issue
                    }
                })?;
                target = Target::Host(host);
                values.push(value);
                continue;
            }
            let mutable = access == Access::Mut;
            let checked = if let Some(g) = &mut generic {
                g.argument(self, i + receiver_count, ty, input)
            } else {
                self.expect(input, ty)
            };
            let mut value = checked.map_err(|e| {
                if e.code == Code::TYPE && e.span == input.span && e.related.is_none() {
                    describe(self, parameter(e))
                } else {
                    e
                }
            })?;
            let Value(ty) = value.ty else { unreachable!() };
            if mutable {
                self.borrow(&value, arg.value.span).map_err(parameter)?;
                if ty.exclusive() {
                    value.kind = Kind::Borrow(self.active_writes.last().unwrap().0);
                }
            } else if self.types.has_view(ty) {
                if access == Access::Take {
                    return Err(parameter(
                        arg.value
                            .span
                            .issue(Code::BORROW, "a view cannot be consumed"),
                    ));
                }
                self.lock_view(&value, arg.value.span)?;
            } else if ty.exclusive() && access == Access::Value {
                self.shared(&mut value, arg.value.span)?;
            }
            values.push(value);
        }
        let result = if let Some(g) = generic {
            let specialized = g.finish(self, hint, site)?;
            self.call_effects(&specialized, &key, name, site, marker, chain_end)
                .map_err(|issue| describe(self, issue))?;
            target = specialized.target;
            specialized.result
        } else {
            sig.result
        };
        if let Target::Collection(op) = sig.target {
            match op {
                Collection::Length if matches!(values[0].kind, Kind::Get(p) if !p.ty.view()) => {
                    // No later operand can mutate the source of a length read.
                    let Kind::Get(p) = values[0].kind else {
                        unreachable!()
                    };
                    values[0].kind = Kind::Borrow(p);
                }
                Collection::Write
                | Collection::Fill
                | Collection::Append
                | Collection::PopOwned
                | Collection::TrimLast => {
                    // These helpers replace the caller's handle directly.
                    let (place, _) = self.active_writes[before];
                    values[0].kind = Kind::Borrow(place);
                }
                _ => {}
            }
        }
        self.active_reads.truncate(reads);
        let writes = self
            .active_writes
            .drain(before..)
            .map(|(slot, _)| slot)
            .collect();
        Ok(Expr {
            span: site,
            ty: Value(result),
            kind: Kind::Call {
                target,
                args: values,
                writes,
            },
        })
    }

    fn binding(&mut self, name: &Name) -> Result<Expr> {
        let span = name.span;
        if self.library
            && let Some(value) = codec::constant(name)
        {
            return Ok(value);
        }
        if !self.library
            && let Some((_, value)) = self.types.constants.get(&name.text)
        {
            return Ok(value.literal(span));
        }
        if let Some(&(id, tag)) = self.types.variants.get(&name.text) {
            return Ok(Expr {
                span,
                ty: Value(Enum(id)),
                kind: Kind::Tag(tag),
            });
        }
        let Some(local) = self.scopes.lookup(name) else {
            if self.signatures.contains_key(name.text.as_str()) {
                return Err(span.issue(
                    Code::TYPE,
                    format!("function '{}' requires parentheses", name.text),
                ));
            }
            return Err(span.issue(Code::UNKNOWN, format!("unknown binding '{}'", name.text)));
        };
        if self.closures.contains_key(&local.slot) {
            return Err(span.issue(
                Code::TYPE,
                "a local closure requires a call or an immutable binding",
            ));
        }
        if let Some(declaration) = self.pending.remove(&local.slot) {
            self.result_bindings.insert(local.slot, declaration);
        }
        let ty = self.locals[local.slot];
        Ok(Expr::new(
            span,
            Value(ty),
            Kind::Get(Place::new(local.slot, 0, ty)),
        ))
    }

    fn field(&mut self, source: &ast::Expr, name: &Name) -> Result<Expr> {
        let receiver = self.value(source)?;
        let Value(Record(id)) = receiver.ty else {
            return Err(name
                .span
                .issue(Code::TYPE, "field access requires a record"));
        };
        let record = &self.types.records[id];
        let Some((index, field)) = record
            .fields
            .iter()
            .enumerate()
            .find(|(_, f)| f.name == name.text)
        else {
            return Err(name.span.issue(
                Code::UNKNOWN,
                format!("unknown field '{}.{}'", record.name, name.text),
            ));
        };
        let (offset, ty) = (field.offset, field.ty);
        if self.types.maps.contains_key(&id) {
            if !self.library {
                return Err(name.span.issue(Code::PRIVATE, "map storage is private"));
            }
            return self.project(receiver, name.span, ty, offset, None);
        }
        let module = self.types.source;
        let decl = &self.types.record_decl(id).fields[index];
        if decl.visibility < module.boundary(name.span, decl.name.span) {
            return Err(name
                .span
                .issue(Code::PRIVATE, format!("field '{}' is private", name.text))
                .note(decl.name.span, "field declared here"));
        }
        self.project(
            receiver,
            name.span,
            ty,
            offset,
            (!decl.mutable).then_some(decl.name.span),
        )
    }

    fn project(
        &mut self,
        receiver: Expr,
        span: Span,
        ty: Type,
        offset: usize,
        immutable: Option<Span>,
    ) -> Result<Expr> {
        let kind = match receiver.kind {
            Kind::Get(base) => Kind::Get(Place {
                slot: base.slot,
                offset: base.offset + offset,
                immutable: base.immutable.or(immutable),
                ty,
            }),
            _ => {
                self.reserve_slots(self.types.width(ty), span)?;
                Kind::Field(Box::new(receiver), offset)
            }
        };
        Ok(Expr::new(span, Value(ty), kind))
    }

    fn evaluate_constant(&self, value: &ast::Expr) -> Result<crate::constant::Constant> {
        crate::constant::evaluate(value, &|n| {
            if let Some(local) = self.scopes.lookup(n) {
                self.constants.get(&local.slot).cloned()
            } else {
                self.types.constants.get(&n.text).map(|(_, c)| c.clone())
            }
        })
    }

    fn assign(
        &mut self,
        span: Span,
        mode: ast::Assignment,
        annotation: Option<&ast::Type>,
        target: &ast::Expr,
        value: &ast::Expr,
    ) -> Result<Expr> {
        let mutable = mode == ast::Assignment::Mutable;
        let (place, rhs) = if let Some(name) = self.scopes.declaration(mode, target) {
            if annotation.is_some() && matches!(value.kind, ast::Kind::Closure { .. }) {
                return Err(name
                    .span
                    .issue(Code::TYPE, "a closure requires an inferred binding"));
            }
            if let ast::Kind::Closure { params, body } = &value.kind {
                if mode != ast::Assignment::Immutable {
                    return Err(span.issue(Code::TYPE, "declare a closure with 'let'"));
                }
                return self.closure(name, params, body);
            }
            if annotation.is_none()
                && mode == ast::Assignment::Immutable
                && let ast::Kind::Name(source) = &value.kind
                && let Some(local) = self.scopes.lookup(source)
                && let Some(closure) = self.closures.get(&local.slot).cloned()
            {
                let slot = self.declare(name, Unit, false)?;
                self.closures.insert(slot, closure);
                return Ok(Expr::new(span, Value(Unit), Kind::Unit));
            }
            let constant = if mode == ast::Assignment::Constant {
                Some(self.evaluate_constant(value)?)
            } else {
                None
            };
            let rhs = match &constant {
                Some(c) => c.literal(value.span),
                None if annotation.is_some() => {
                    let ty = self
                        .types
                        .signature_type(annotation.unwrap(), &self.substitutions)?;
                    self.expect(value, ty)?
                }
                None => self.expr(value)?,
            };
            let Value(ty) = rhs.ty else {
                return Err(span.issue(Code::TYPE, "binding requires a value"));
            };
            let slot = self.declare(name, ty, mutable)?;
            if let Some(c) = constant {
                self.constants.insert(slot, c);
            }
            if self.types.has_view(ty) {
                self.view_sources.insert(slot, self.origin(&rhs)?);
            }
            (Place::new(slot, 0, ty), rhs)
        } else {
            if mutable {
                return Err(span.issue(Code::MUTATION, "mut declarations require a fresh name"));
            }
            let lhs = self.value(target)?;
            let place = self.writable(&lhs, target.span)?;
            (place, self.expect(value, place.ty)?)
        };
        Ok(Expr::new(
            span,
            Value(Unit),
            Kind::Set(place, Box::new(rhs)),
        ))
    }

    fn binary(&mut self, span: Span, op: Op, left: &ast::Expr, right: &ast::Expr) -> Result<Expr> {
        let source = left;
        let mut left = self.value(source)?;
        let right_source = right;
        let right = self.expr_hint(right, (left.ty == Value(Float)).then_some(Float))?;
        self.require_handled(right.ty, right.span)?;
        if let Some(target) = self.proven(op, source, right_source, &left, &right) {
            return Ok(Expr::new(
                span,
                Value(Int),
                Kind::Call {
                    target,
                    args: vec![left, right],
                    writes: vec![],
                },
            ));
        }
        if right.ty == Value(Float) {
            left = self.compatible(source, left, Float)?;
        }
        let (left, right) = if op == Op::Equal {
            self.equality(left, right)
        } else {
            (left, right)
        };
        let mut left = self.base_value(left);
        let right = self.base_value(right);
        if op == Op::Equal
            && let Value(ty) = left.ty
            && (matches!(ty, Text | Enum(_)) || self.opaque_equality == Some(ty))
        {
            if right.ty != Value(ty) {
                return Err(self.mismatch(right.span, ty, right.ty));
            }
            let target = if ty == Text {
                Target::TextCompare { exact: true }
            } else {
                Target::Collection(Collection::KeyEqual)
            };
            return Ok(Expr::new(
                span,
                Value(Bool),
                Kind::Call {
                    target,
                    args: vec![left, right],
                    writes: vec![],
                },
            ));
        }
        if left.ty == Value(Decimal) || right.ty == Value(Decimal) {
            return self.decimal_binary(span, op, left, right);
        }
        if right.ty == Value(Float)
            && let ast::Kind::Int(n) = source.kind
        {
            left = if op == Op::Sub && span == source.span && n == 0 {
                Expr::new(span, Value(Float), Kind::Float((-0.0f64).to_bits()))
            } else {
                float_literal(source.span, n)?
            };
        }
        let (operand, output) = match op {
            _ if left.ty == Value(Float) => (
                Float,
                Value(match op {
                    Op::Floor | Op::Mod => {
                        return Err(span
                            .issue(Code::TYPE, "floor division and modulo require Int operands"));
                    }
                    Op::Div | Op::Add | Op::Sub | Op::Mul => Float,
                    _ => Bool,
                }),
            ),
            Op::Equal if left.ty == Value(Bool) => (Bool, Value(Bool)),
            Op::Less | Op::Greater | Op::LessEqual | Op::GreaterEqual | Op::Equal => {
                (Int, Value(Bool))
            }
            Op::Add | Op::Sub | Op::Mul => (Int, Value(Outcome(0))),
            Op::Div | Op::Floor | Op::Mod => {
                use crate::numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION, OVERFLOW};
                let errors: &[i32] = match op {
                    Op::Div => &[OVERFLOW, DIVISION_BY_ZERO, INEXACT_DIVISION],
                    Op::Floor => &[OVERFLOW, DIVISION_BY_ZERO],
                    _ => &[DIVISION_BY_ZERO],
                };
                (Int, Value(self.types.numeric_result(Int, errors)))
            }
        };
        if left.ty != Value(operand) {
            return Err(span.issue(
                Code::TYPE,
                format!(
                    "expected {operand:?} operand, found {}",
                    self.types.describe(left.ty)
                ),
            ));
        }
        if right.ty != Value(operand) {
            return Err(self.mismatch(right.span, operand, right.ty));
        }
        Ok(Expr::new(
            span,
            output,
            Kind::Binary(op, Box::new(left), Box::new(right)),
        ))
    }

    fn take(&mut self, span: Span, inner: &ast::Expr) -> Result<Expr> {
        if !matches!(inner.kind, ast::Kind::Name(_)) {
            return Err(inner
                .span
                .issue(Code::TAKE, "take requires a whole binding"));
        }
        let expr = self.expr(inner)?;
        let Kind::Get(place) = expr.kind else {
            return Err(inner
                .span
                .issue(Code::TAKE, "take requires a local binding"));
        };
        if self.types.has_view(place.ty) {
            return Err(span.issue(Code::BORROW, "a view cannot be consumed"));
        }
        self.unlocked(place.slot, span)?;
        if let Some((_, first)) = self
            .active_writes
            .iter()
            .find(|(p, _)| p.slot == place.slot)
        {
            return Err(span
                .issue(Code::BORROW, "cannot move a borrowed argument")
                .note(*first, "mutable argument here"));
        }
        Ok(Expr::new(span, expr.ty, Kind::Move(place)))
    }

    fn try_expr(&mut self, span: Span, inner: &ast::Expr, hint: Option<Type>) -> Result<Expr> {
        // A call's result hint constrains only its successful payload. Do
        // not coerce the entire fallible expression to that payload type.
        let success = hint.filter(|_| matches!(inner.kind, ast::Kind::Call { .. }));
        let expr = self.expression(inner, success)?;
        let Value(Outcome(id)) = expr.ty else {
            let issue = span.issue(
                Code::PROPAGATION,
                format!(
                    "try requires a fallible expression, found {}",
                    self.types.describe(expr.ty)
                ),
            );
            return Err(self.describe_result(inner, &expr, issue));
        };
        let outcome = &self.types.outcomes[id];
        self.propagate(span, &self.types.error_sets[outcome.errors])
            .map_err(|issue| self.describe_result(inner, &expr, issue))?;
        Ok(Expr::new(
            span,
            Value(outcome.success),
            Kind::Try(Box::new(expr)),
        ))
    }

    fn fail(&mut self, span: Span, error: &ast::Expr) -> Result<Expr> {
        let value = self.value(error)?;
        match value.ty {
            Value(Enum(id)) => self.propagate(span, &[id])?,
            Value(Errors(set)) => self.propagate(span, &self.types.error_sets[set])?,
            _ => {
                return Err(error
                    .span
                    .issue(Code::TYPE, "fail requires an error enum value"));
            }
        }
        Ok(Expr::new(span, Never, Kind::Fail(Box::new(value))))
    }

    fn break_expr(&mut self, span: Span, value: Option<&ast::Expr>) -> Result<Expr> {
        let Some(exit) = self.loops.last() else {
            return Err(span.issue(Code::CONTROL, "break outside a loop"));
        };
        let hint = exit.hint();
        let value = if let Some(source) = value {
            let result = self.expr_hint(source, hint)?;
            if !matches!(hint, Some(Outcome(_))) {
                self.require_handled(result.ty, source.span)?;
            }
            Some(Box::new(result))
        } else {
            None
        };
        let ty = value.as_ref().map_or(Value(Unit), |v| v.ty);
        let exit = self.loops.last_mut().unwrap();
        if let Some((previous, at)) = exit.first {
            if ty != previous {
                return Err(span
                    .issue(
                        Code::TYPE,
                        format!(
                            "incompatible break results: {} and {}",
                            self.types.describe(previous),
                            self.types.describe(ty)
                        ),
                    )
                    .note(at, "first break here"));
            }
        } else {
            exit.first = Some((ty, span));
        }
        Ok(Expr::new(span, Never, Kind::Break(value)))
    }

    fn if_expr(
        &mut self,
        span: Span,
        condition: &ast::Expr,
        then: &ast::Block,
        otherwise: &ast::Block,
        hint: Option<Type>,
    ) -> Result<Expr> {
        let condition = Box::new(self.expect(condition, Bool)?);
        let hint = hint.or_else(|| self.numeric_hint([then, otherwise]));
        let yes = self.block_hint(then, hint)?;
        let no = self.block_hint(
            otherwise,
            hint.or_else(|| match tail(&yes) {
                Value(t) => Some(t),
                Never => None,
            }),
        )?;
        let ty = join(self.types, span, (then, &yes), (otherwise, &no))?;
        Ok(Expr::new(
            span,
            ty,
            Kind::If {
                condition,
                then: yes,
                otherwise: no,
            },
        ))
    }

    fn sequence(&mut self, span: Span, body: &ast::Block, hint: Option<Type>) -> Result<Expr> {
        let block = self.block_hint(body, hint)?;
        Ok(Expr::new(span, tail(&block), Kind::Sequence(block)))
    }

    fn discard(&mut self, span: Span, inner: &ast::Expr) -> Result<Expr> {
        let value = self.value(inner)?;
        if matches!(value.ty, Value(Unit) | Never) {
            return Err(span.issue(Code::TYPE, "'discard' requires a non-Unit value"));
        }
        Ok(Expr::new(span, Value(Unit), Kind::Discard(Box::new(value))))
    }

    fn expr(&mut self, source: &ast::Expr) -> Result<Expr> {
        self.expr_hint(source, None)
    }

    fn expr_hint(&mut self, source: &ast::Expr, hint: Option<Type>) -> Result<Expr> {
        let value = self.expression(source, hint)?;
        if let Some(ty) = hint {
            self.compatible(source, value, ty)
        } else {
            Ok(value)
        }
    }

    fn expression(&mut self, source: &ast::Expr, hint: Option<Type>) -> Result<Expr> {
        use ast::Kind as A;
        let span = source.span;
        let (ty, kind) = match &source.kind {
            A::Closure { .. } => return Err(span.issue(Code::TYPE, "declare a closure with 'let'")),
            A::Sequence(body) => return self.sequence(span, body, hint),
            A::Int(n) if hint == Some(Float) => return float_literal(span, *n),
            A::Int(n) | A::IntLimit(n) => (Value(Int), Kind::Int(*n)),
            A::Float(n) => (Value(Float), Kind::Float(*n)),
            A::Decimal(n) => (Value(Decimal), Kind::Decimal(*n)),
            A::Text(s) => (Value(Text), Kind::Text(s.clone())),
            A::Array(values) if matches!(hint, Some(ArrayText | Array(_) | OwnedArray(_))) => {
                let items = values
                    .iter()
                    .map(|&v| ast::Expr {
                        kind: A::Int(v),
                        span,
                    })
                    .collect::<Vec<_>>();
                return self.array_elements(span, &items, hint);
            }
            A::Elements(items) => return self.array_elements(span, items, hint),
            A::Array(values) => (Value(ArrayInt), Kind::Array(values.clone())),
            A::Bool(b) => (Value(Bool), Kind::Bool(*b)),
            A::Unit => (Value(Unit), Kind::Unit),
            A::Name(name) if self.types.constructors.contains_key(&name.text) => {
                return self.variant(name, None, hint);
            }
            A::Name(name) => return self.binding(name),
            A::Field(source, name) => return self.field(source, name),
            A::As(input, view) => return self.as_view(input, view, span),
            A::Assign {
                mode,
                annotation,
                target,
                value,
            } => return self.assign(span, *mode, annotation.as_deref(), target, value),
            A::Binary { op, left, right } => return self.binary(span, *op, left, right),
            A::Call {
                receiver,
                name,
                marker,
                args,
                type_args,
                end,
                ..
            } => {
                if receiver.is_none() && matches!(name.text.as_str(), "Int" | "Float" | "Decimal") {
                    if let Some(at) = marker {
                        return Err(at.issue(Code::PURE, "numeric conversion does not require do"));
                    }
                    if !type_args.is_empty() {
                        return Err(span.issue(Code::ARITY, "unexpected conversion type arguments"));
                    }
                    return self.conversion(name, args);
                }
                if receiver.is_none()
                    && (matches!(name.text.as_str(), "Ok" | "Err")
                        || self.types.constructors.contains_key(&name.text))
                {
                    if let Some(at) = marker {
                        return Err(
                            at.issue(Code::PURE, "constructing a variant does not require do")
                        );
                    }
                    if !type_args.is_empty() {
                        return Err(name
                            .span
                            .issue(Code::ARITY, "use a typed binding for a variant"));
                    }
                    return self.variant(name, Some(args), hint);
                }
                let mut call = self.call(source, hint)?;
                if matches!(
                    call.kind,
                    Kind::Call {
                        target: Target::Assert,
                        ..
                    }
                ) {
                    call.span.end = *end;
                }
                return Ok(call);
            }
            A::Discard(inner) => return self.discard(span, inner),
            A::Take(inner) => return self.take(span, inner),
            A::Try(inner) => return self.try_expr(span, inner, hint),
            A::Fail(error) => return self.fail(span, error),
            A::Loop {
                control,
                body,
                otherwise,
            } => {
                return self.loop_expr(span, control, body, otherwise, hint);
            }
            A::Break(value) => return self.break_expr(span, value.as_deref()),
            A::Continue => {
                if self.loops.is_empty() {
                    return Err(span.issue(Code::CONTROL, "continue outside a loop"));
                }
                (Never, Kind::Continue)
            }
            A::If {
                condition,
                then,
                otherwise,
            } => return self.if_expr(span, condition, then, otherwise, hint),
            A::Switch { value, arms } => return self.switch(value, arms, span, hint),
        };
        Ok(Expr { span, ty, kind })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_fields_can_share_a_location_without_sharing_identity() {
        let source = r#"type Pair
  label: String = "label"
  mut count: Int = 42

fn make() -> Pair => Pair()

fn update(mut pair: Pair)
  let saved = pair.label
  pair.count = 43
  discard saved
"#;
        let checked = |source: &str| {
            let unit = crate::parser::parse_mapped(source, false, |_| Span { start: 0, end: 1 })?;
            lower(&unit.module)
        };
        let program = checked(source).unwrap();
        let Kind::Call { args, .. } = &program.functions[0].body[0].kind else {
            panic!("constructor expected")
        };
        assert!(matches!(&args[0].kind,Kind::Text(s) if s=="label"));
        assert!(matches!(args[1].kind, Kind::Int(42)));
        let blocked = source.replace("pair.count = 43", r#"pair.label = "changed""#);
        assert_eq!(checked(&blocked).unwrap_err().code, Code::MUTATION);
    }
}
