//! Canonical contracts derive from the same resolved declarations and effect
//! expander as type checking. Source offsets and bodies are not contract data.
use super::{
    Problem, Project, Result,
    link::{Linked, Reference},
};
use crate::{
    Span,
    ast::{Access, Name, Type, Visibility},
    check,
    effects::{Aliases, Effects},
    ir,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Serialize, PartialEq, Eq)]
pub(super) struct Parameter {
    pub name: String,
    #[serde(rename = "labelRequired", skip_serializing_if = "Option::is_none")]
    pub label_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    pub access: &'static str,
    #[serde(rename = "type")]
    pub ty: String,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
pub(super) struct Field {
    #[serde(flatten)]
    pub parameter: Parameter,
    pub visibility: Visibility,
    pub default: Option<String>,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Associated {
    Effects {
        #[serde(skip_serializing_if = "Option::is_none")]
        within: Option<Effects>,
        #[serde(skip_serializing_if = "Option::is_none")]
        effects: Option<Effects>,
    },
    Alias {
        #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
        ty: Option<String>,
    },
    Errors {
        #[serde(skip_serializing_if = "BTreeSet::is_empty")]
        fails: BTreeSet<String>,
    },
}

#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Contract {
    Interface {
        #[serde(skip_serializing_if = "BTreeSet::is_empty")]
        within: Effects,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        associated: BTreeMap<String, Associated>,
        #[serde(rename = "typeLevel")]
        type_level: bool,
        methods: BTreeSet<String>,
    },
    Implementation {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        derived: bool,
        #[serde(rename = "wireFields", skip_serializing_if = "Vec::is_empty")]
        wire_fields: Vec<Field>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        associated: BTreeMap<String, Associated>,
        #[serde(rename = "typeLevel")]
        type_level: bool,
        owner: String,
        interface: String,
    },
    Constant {
        #[serde(rename = "type")]
        ty: String,
        value: String,
    },
    Function {
        #[serde(
            skip_serializing_if = "Vec::is_empty",
            rename = "receiverTypeParameters"
        )]
        receiver_generics: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty", rename = "typeParameters")]
        generics: Vec<String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        bounds: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        requirement: bool,
        parameters: Vec<Parameter>,
        returns: String,
        fails: BTreeSet<String>,
        #[serde(skip_serializing_if = "BTreeSet::is_empty")]
        forbids: BTreeSet<String>,
        effects: Option<Effects>,
    },
    Domain {
        nominal: bool,
        base: String,
        validator: Option<String>,
    },
    Restrictions {
        forbids: BTreeSet<String>,
    },
    Errors {
        fails: BTreeSet<String>,
    },
    Effects {
        effects: Option<Effects>,
    },
    Record {
        #[serde(skip_serializing_if = "Vec::is_empty", rename = "typeParameters")]
        generics: Vec<String>,
        init: Visibility,
        fields: Vec<Field>,
    },
    Enum {
        #[serde(skip_serializing_if = "Vec::is_empty", rename = "typeParameters")]
        generics: Vec<String>,
        variants: Vec<String>,
    },
}

pub(super) struct Symbol {
    pub contract: Contract,
    pub visibility: crate::ast::Visibility,
    pub span: Span,
}

#[derive(Default, Serialize)]
pub(super) struct Requirements {
    pub effects: Effects,
    pub calls: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Protection {
    WriteBackOnReturn,
    RejectEscapeAfterWrite,
    BySpecialization,
}

pub(super) struct Mutation {
    pub parameters: Vec<(usize, Protection)>,
    pub result: ir::Type,
    pub fails: bool,
    pub external: bool,
}

impl Mutation {
    fn of(f: &ir::Function, elements: &[ir::Type]) -> Option<Self> {
        use ir::Type::{Outcome, Parameter};
        if f.mutable_params.is_empty()
            || (!f.fails && !matches!(f.result, Outcome(_) | Parameter(_)))
        {
            return None;
        }
        let parameters = f
            .mutable_params
            .iter()
            .map(|&index| {
                let ty = f.locals[index];
                // The declaration may later specialize to Buffer or Array[Buffer].
                let protection = if ty.exclusive() {
                    Protection::RejectEscapeAfterWrite
                } else if matches!(ty, Parameter(_))
                    || matches!(ty.array_element(elements), Some(Parameter(_)))
                {
                    Protection::BySpecialization
                } else {
                    Protection::WriteBackOnReturn
                };
                (index, protection)
            })
            .collect();
        Some(Self {
            parameters,
            result: f.result,
            fails: f.fails,
            external: !f.effects.is_empty(),
        })
    }
}

pub(super) struct Checked {
    pub module: crate::ast::Module,
    pub program: ir::Module,
}

pub(super) struct Index<'a> {
    pub test_helpers: BTreeSet<String>,
    pub documentation: BTreeMap<String, super::docs::Documentation>,
    pub project: &'a Project,
    pub symbols: BTreeMap<String, Symbol>,
    pub incoming: BTreeMap<String, Vec<Reference>>,
    pub builtins: Vec<check::BuiltinSite>,
    pub problem: Option<Problem>,
    pub additional: Vec<Problem>,
    pub unused_modules: Vec<Name>,
    pub qualified_refs: BTreeMap<usize, String>,
    pub memory: BTreeMap<String, Value>,
    pub requirements: BTreeMap<String, Requirements>,
    pub mutations: BTreeMap<String, Mutation>,
    pub authority: super::authority::Graph,
}

fn names(items: &[Name]) -> BTreeSet<String> {
    items.iter().map(|n| n.text.clone()).collect()
}

pub(super) fn reference(refs: &mut Vec<Reference>, from: &str, name: &Name, kind: &'static str) {
    let target = name.invalid_target().unwrap_or(&name.text);
    if target.contains('.') {
        refs.push(Reference {
            from: from.to_owned(),
            to: target.into(),
            kind,
            span: name.span,
        });
    }
}

fn ty(ty: &Type, from: &str, refs: &mut Vec<Reference>, sets: &crate::sets::Sets) -> String {
    match ty {
        Type::Infer(_) => "_".into(),
        Type::Interval(_, lo, hi) => format!("Int[{lo}..={hi}]"),
        Type::Int => "Int".into(),
        Type::Float => "Float".into(),
        Type::Decimal => "Decimal".into(),
        Type::Text => "String".into(),
        Type::Bool => "Bool".into(),
        Type::Unit => "Unit".into(),
        Type::ArrayInt => "Array[Int]".into(),
        Type::ArrayText => "Array[String]".into(),
        Type::BufferInt => "Buffer[Int]".into(),
        Type::BufferByte => "Buffer[Byte]".into(),
        Type::ViewByte => "View[Byte]".into(),
        Type::Byte(_) => "Byte".into(),
        Type::ViewInt => "View[Int]".into(),
        Type::Named(n) => {
            reference(refs, from, n, "type");
            n.text.clone()
        }
        Type::Applied(name, args) => {
            reference(refs, from, name, "type");
            let items = args
                .iter()
                .map(|a| self::ty(a, from, refs, sets))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{}[{items}]", name.text)
        }
        Type::Result(_, inner, errors) => {
            for n in errors {
                reference(refs, from, n, "type");
            }
            let inner = self::ty(inner, from, refs, sets);
            format!(
                "Result[{inner}, {}]",
                names(&sets.expand(errors))
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" | ")
            )
        }
    }
}

pub(super) fn contracts(
    linked: &Linked,
    refs: &mut Vec<Reference>,
) -> crate::diagnostic::Result<BTreeMap<String, Symbol>> {
    let ast = &linked.module;
    // Invalidated aliases have unknown sets while a caller is being
    // migrated. Strict lowering below still emits the original diagnostic.
    let mut aliases = Aliases::definitions(ast)?;
    let sets = crate::sets::Sets::collect("error", &ast.errors)?;
    let bounds = crate::sets::Sets::collect("restriction", &ast.restrictions)?;
    let mut symbols = BTreeMap::new();
    let mut add = |name: String, span: Span, contract: Contract| {
        symbols.insert(
            name,
            Symbol {
                span,
                visibility: linked.module.visibility(span),
                contract,
            },
        );
    };
    let constants = crate::constant::collect(ast)?;
    // A partial index can precede type checking. Follow only transparent
    // aliases, with a finite bound even when an invalid program has cycles.
    let aliases_by_name: BTreeMap<_, _> = ast
        .domains
        .iter()
        .filter(|d| !d.nominal && d.validator.is_none())
        .map(|d| (d.name.text.as_str(), &d.base))
        .collect();
    let default_value = |expr: Option<&crate::ast::Expr>, ty: &Type| {
        expr.map(|expr| {
            let value = crate::constant::resolved(expr, &constants)?;
            let mut target = ty;
            for _ in 0..aliases_by_name.len() {
                let Type::Named(name) = target else { break };
                let Some(base) = aliases_by_name.get(name.text.as_str()) else {
                    break;
                };
                target = base;
            }
            let target = match target {
                Type::Float => ir::Type::Float,
                Type::Decimal => ir::Type::Decimal,
                _ => value.ty(),
            };
            value.for_default(expr, target).map(|v| v.contract().1)
        })
        .transpose()
    };
    let associated = |members: &[crate::ast::Associated],
                      id: &str,
                      refs: &mut Vec<Reference>,
                      aliases: &mut Aliases| {
        members
            .iter()
            .map(|member| {
                use crate::ast::AssociatedKind::*;
                let data = match &member.kind {
                    Effects { within, value } => {
                        for n in within.iter().chain(value.iter().flatten()) {
                            reference(refs, id, n, "effect");
                        }
                        Associated::Effects {
                            within: value
                                .is_none()
                                .then(|| aliases.expand(within).unwrap_or_else(|_| names(within))),
                            effects: value
                                .as_ref()
                                .map(|v| aliases.expand(v).unwrap_or_else(|_| names(v))),
                        }
                    }
                    Alias(t) => Associated::Alias {
                        ty: t.as_ref().map(|t| ty(t, id, refs, &sets)),
                    },
                    Errors(members) => {
                        for n in members {
                            reference(refs, id, n, "type");
                        }
                        Associated::Errors {
                            fails: names(&sets.expand(members)),
                        }
                    }
                };
                (member.name.text.clone(), data)
            })
            .collect::<BTreeMap<_, _>>()
    };
    for view in &ast.interfaces {
        for n in &view.within {
            reference(refs, &view.name.text, n, "effect");
        }
        let methods = ast
            .functions
            .iter()
            .filter(|f| {
                f.requirement() && f.owner.as_ref().is_some_and(|o| o.text == view.name.text)
            })
            .map(|f| f.name.text.clone())
            .collect();
        add(
            view.name.text.clone(),
            view.name.span,
            Contract::Interface {
                within: aliases
                    .expand(&view.within)
                    .unwrap_or_else(|_| names(&view.within)),
                associated: associated(&view.associated, &view.name.text, refs, &mut aliases),
                methods,
                type_level: view.type_level,
            },
        );
    }
    for imp in &ast.implementations {
        let id = format!("{} as {}", imp.owner.text, imp.interface.text);
        reference(refs, &id, &imp.owner, "type");
        reference(refs, &id, &imp.interface, "type");
        let bindings = associated(&imp.associated, &id, refs, &mut aliases);
        add(
            id,
            imp.interface.span,
            Contract::Implementation {
                derived: imp.derive.is_some(),
                wire_fields: vec![],
                associated: bindings,
                type_level: imp.type_level,
                owner: imp.owner.text.clone(),
                interface: imp.interface.text.clone(),
            },
        );
    }
    for (name, (span, constant)) in &constants {
        let (ty, value) = constant.contract();
        add(
            name.clone(),
            *span,
            Contract::Constant {
                ty: ty.into(),
                value,
            },
        );
    }
    for (name, members) in &ast.restrictions {
        for n in members {
            reference(refs, &name.text, n, "restriction");
        }
        add(
            name.text.clone(),
            name.span,
            Contract::Restrictions {
                forbids: names(&bounds.expand(members)),
            },
        );
    }
    for (name, members) in &ast.errors {
        for n in members {
            reference(refs, &name.text, n, "type");
        }
        add(
            name.text.clone(),
            name.span,
            Contract::Errors {
                fails: names(&sets.expand(members)),
            },
        );
    }
    for (name, members) in &ast.effects {
        for n in members {
            reference(refs, &name.text, n, "effect");
        }
        add(
            name.text.clone(),
            name.span,
            Contract::Effects {
                effects: aliases.expand(std::slice::from_ref(name)).ok(),
            },
        );
    }
    for d in &ast.domains {
        let base = ty(&d.base, &d.name.text, refs, &sets);
        if let Some(predicate) = &d.validator {
            reference(refs, &d.name.text, predicate, "call");
        }
        add(
            d.name.text.clone(),
            d.name.span,
            Contract::Domain {
                nominal: d.nominal,
                base,
                validator: d.validator.as_ref().map(|n| n.text.clone()),
            },
        );
    }
    for r in &ast.records {
        let fields = r
            .fields
            .iter()
            .map(|field| {
                let default = default_value(field.default.as_ref(), &field.ty)?;
                Ok(Field {
                    parameter: Parameter {
                        label_required: None,
                        default: None,
                        name: field.name.text.clone(),
                        ty: ty(&field.ty, &r.name.text, refs, &sets),
                        access: if field.mutable { "mut" } else { "value" },
                    },
                    visibility: field.visibility,
                    default,
                })
            })
            .collect::<crate::diagnostic::Result<_>>()?;
        add(
            r.name.text.clone(),
            r.name.span,
            Contract::Record {
                generics: r.generics.iter().map(|p| p.text.clone()).collect(),
                init: r.init,
                fields,
            },
        );
    }
    for e in &ast.enums {
        let variants = e
            .variants
            .iter()
            .zip(&e.payloads)
            .map(|(v, fields)| {
                let name = v.text.rsplit('.').next().unwrap();
                if fields.is_empty() {
                    return name.to_owned();
                }
                let prefix = if matches!(fields.as_slice(), [p] if p.label_required) {
                    "*, "
                } else {
                    ""
                };
                let fields = fields
                    .iter()
                    .map(|p| {
                        let label = p.label.as_ref().map_or("_", |n| n.text.as_str());
                        format!("{label}: {}", ty(&p.ty, &e.name.text, refs, &sets))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{name}({prefix}{fields})")
            })
            .collect();
        add(
            e.name.text.clone(),
            e.name.span,
            Contract::Enum {
                generics: e.generics.iter().map(|p| p.text.clone()).collect(),
                variants,
            },
        );
    }
    for f in &ast.functions {
        // SDK helpers have no source-level identity, including in suffix lookups.
        if f.name.text.starts_with("$std.") {
            continue;
        }
        let id = check::key(f);
        let parameters = f
            .params
            .iter()
            .map(|p| {
                Ok(Parameter {
                    label_required: p.label.as_ref().map(|_| p.label_required),
                    default: default_value(p.default.as_ref(), &p.ty)?,
                    name: if p.name.text == "@" {
                        "@".into()
                    } else {
                        p.label
                            .as_ref()
                            .map_or_else(|| "_".into(), |n| n.text.clone())
                    },
                    access: match p.access {
                        Access::Value => "value",
                        Access::Mut => "mut",
                        Access::Take => "take",
                    },
                    ty: ty(&p.ty, &id, refs, &sets),
                })
            })
            .collect::<crate::diagnostic::Result<_>>()?;
        let returns = ty(&f.result, &id, refs, &sets);
        for view in f.bounds.values() {
            reference(refs, &id, view, "type");
        }
        for n in &f.fails {
            reference(refs, &id, n, "type");
        }
        for n in &f.forbids {
            reference(refs, &id, n, "restriction");
        }
        for n in &f.effects {
            reference(refs, &id, n, "effect");
        }
        let implicit = if f.type_method() {
            0
        } else {
            f.owner_parameters
        };
        let (receiver, explicit) = f.generics.split_at(implicit);
        add(
            id,
            f.name.span,
            Contract::Function {
                receiver_generics: receiver.iter().map(|p| p.text.clone()).collect(),
                generics: explicit.iter().map(|p| p.text.clone()).collect(),
                bounds: f
                    .bounds
                    .iter()
                    .map(|(k, v)| (k.clone(), v.text.clone()))
                    .collect(),
                requirement: f.requirement(),
                parameters,
                returns,
                fails: names(&sets.expand(&f.fails)),
                forbids: names(&bounds.expand(&f.forbids)),
                effects: aliases.expand(&f.effects).ok(),
            },
        );
    }
    for imp in ast.implementations.iter().filter(|i| i.derive.is_some()) {
        let Some(Symbol {
            contract: Contract::Record { fields, .. },
            ..
        }) = symbols.get(&imp.owner.text)
        else {
            continue;
        };
        let fields = fields.clone();
        let id = format!("{} as {}", imp.owner.text, imp.interface.text);
        if let Some(Symbol {
            contract: Contract::Implementation { wire_fields, .. },
            ..
        }) = symbols.get_mut(&id)
        {
            *wire_fields = fields;
        }
    }
    Ok(symbols)
}

impl Project {
    /// Partial indexes expose declaration and free-call references during
    /// migrations. They never enter the build, execution or edit paths.
    pub(super) fn index(&self, partial: bool, memory: bool) -> Result<Index<'_>> {
        Ok(self.analyze(partial, memory, None, false)?.0)
    }

    pub(super) fn method_index(&self, partial: bool, memory: bool) -> Result<Index<'_>> {
        Ok(self.analyze(partial, memory, None, true)?.0)
    }

    // The lint rules and test runner consume the same successful resolution.
    // Only repair planning may collect redundant markers before strict rechecking.
    pub(super) fn checked_index(
        &self,
        markers: Option<&mut Vec<Span>>,
    ) -> Result<(Index<'_>, Checked)> {
        let (index, checked) = self.analyze(false, false, markers, false)?;
        Ok((
            index,
            checked.expect("strict analysis returns a checked program"),
        ))
    }

    fn analyze(
        &self,
        partial: bool,
        memory: bool,
        markers: Option<&mut Vec<Span>>,
        inspect_details: bool,
    ) -> Result<(Index<'_>, Option<Checked>)> {
        let mut refs = vec![];
        let mut problem = None;
        let linked = match self.resolve_names(Some(&mut refs), false) {
            Ok(m) => m,
            Err(e) if partial => {
                let original = self.problem(e);
                refs.clear();
                let Ok(m) = self.resolve_names(Some(&mut refs), true) else {
                    return Err(original);
                };
                problem = Some(original);
                m
            }
            Err(e) => return Err(self.problem(e)),
        };
        let mut symbols = contracts(&linked, &mut refs).map_err(|e| self.problem(e))?;
        // Public contracts use canonical identities. Navigation and import
        // analysis follow the name chosen by the author at each use site.
        for reference in &mut refs {
            if let Some(original) = linked.interface_refs.get(&reference.span.start) {
                reference.to.clone_from(original);
            }
        }
        let mut documentation = self.documentation_by_name(&linked.module);
        let mut analyses = BTreeMap::new();
        let mut requirements = BTreeMap::new();
        let mut mutations = BTreeMap::new();
        let mut authority = super::authority::Graph::default();
        let mut sites = check::MethodSites {
            builtins: inspect_details.then(Vec::new),
            ..Default::default()
        };
        let mut extra = vec![];
        let recover = partial && problem.is_none();
        let checked = check::index(
            &linked.module,
            &mut sites,
            markers,
            recover.then_some(&mut extra),
        )
        .and_then(|p| self.validate(&linked, p, true, recover.then_some(&mut extra)));
        let ids: Vec<_> = linked.module.functions.iter().map(check::key).collect();
        for site in sites.declarations {
            refs.push(Reference {
                from: ids[site.caller].clone(),
                to: ids[site.target].clone(),
                kind: "call",
                span: site.span,
            });
        }
        // SDK declarations and their internal references share the import's
        // module token. User-written imports and calls have their own spans.
        let sdk_anchors = symbols
            .iter()
            .filter(|(id, _)| id.starts_with("std."))
            .map(|(_, symbol)| symbol.span.start)
            .collect::<BTreeSet<_>>();
        if !sdk_anchors.is_empty() {
            refs.retain(|r| !sdk_anchors.contains(&r.span.start));
            // Comments on a use clause belong to the importing source file.
            documentation.retain(|id, _| {
                symbols
                    .get(id)
                    .is_some_and(|s| !sdk_anchors.contains(&s.span.start))
            });
        }
        let checked = match checked {
            Ok(mut program) => {
                let declared: Vec<_> = program
                    .functions
                    .iter()
                    .map(|f| crate::effects::display(&f.effects))
                    .collect();
                for (id, required) in ids.iter().zip(&declared) {
                    if let Some(Symbol {
                        contract: Contract::Function { effects, .. },
                        ..
                    }) = symbols.get_mut(id)
                    {
                        *effects = Some(required.clone());
                    }
                }
                authority =
                    super::authority::Graph::collect(self, &linked.module, &mut program, &symbols);
                let managed = |ty: ir::Type| match ty {
                    ir::Type::Record(id) | ir::Type::Choice(id) => {
                        program.records[id].scalars.iter().any(|t| t.managed())
                    }
                    ir::Type::Outcome(id) => {
                        program.outcomes[id].scalars.iter().any(|t| t.managed())
                    }
                    _ => ty.managed(),
                };
                for (id, function) in ids.iter().zip(program.functions.iter_mut()) {
                    let mut sites = vec![];
                    let mut counts = BTreeMap::new();
                    let mut needs = Requirements::default();
                    if inspect_details
                        && let Some(mutation) = Mutation::of(function, &program.elements)
                    {
                        mutations.insert(id.clone(), mutation);
                    }
                    // A synthetic body has no source range in the application.
                    // Report its operations at the import of this member.
                    let origin = symbols
                        .get(id)
                        .filter(|_| id.starts_with("std."))
                        .map(|s| s.span);
                    for expr in &mut function.body {
                        expr.visit_mut(&mut |e| {
                            if let ir::Kind::Call{target,..}=e.kind {
                                let callee=match target {
                                    ir::Target::Host(h)=>super::authority::external(h).map(|(name,eff)|(name,Effects::from([eff.to_owned()]))),
                                    ir::Target::Function(i)=>{
                                        let decl=program.specializations.get(&i).copied().unwrap_or(i);
                                        ids.get(decl).filter(|_|!declared[i].is_empty()).map(|id|(id.as_str(),declared[i].clone()))
                                    },
                                    _=>None,
                                };
                                if let Some((name,effects))=callee {
                                    needs.effects.extend(effects.iter().cloned());
                                    needs.calls.push(json!({"name":name,"effects":effects,"location":self.location(origin.unwrap_or(e.span))}));
                                }
                            }
                            if memory && let Some(op) = storage_op(e, &managed, &program.library) {
                                *counts.entry(op).or_insert(0usize) += 1;
                                sites
                                    .push(json!({"operation":op,"location":self.location(origin.unwrap_or(e.span))}));
                            }
                        });
                    }
                    requirements.insert(id.clone(), needs);
                    if memory {
                        analyses.insert(id.clone(),json!({
                            "measured":false, "sites":sites, "counts":counts,
                            "dropSlots":function.drops.len(),"viewBindings":function.view_sources.len(),
                            "mutableParameters":function.mutable_params.len(),
                            "runtimeAllocations":null,"copiedBytes":null,
                        }));
                    }
                }
                Some(Checked {
                    module: linked.module,
                    program,
                })
            }
            Err(e) => {
                // Finish the reference index so strict reports can include caller impact.
                problem.get_or_insert_with(|| self.problem(e));
                None
            }
        };
        refs.sort_by_key(|r| (r.span.start, r.span.end, r.kind));
        refs.dedup_by(|a, b| {
            a.span == b.span && a.kind == b.kind && a.from == b.from && a.to == b.to
        });
        let mut incoming = BTreeMap::<String, Vec<Reference>>::new();
        for mut r in refs {
            let Some(target) = symbols.get(&r.to) else {
                if r.to.starts_with("std.") {
                    incoming.entry(r.to.clone()).or_default().push(r);
                }
                continue;
            };
            if r.kind == "call"
                && matches!(
                    target.contract,
                    Contract::Record { .. } | Contract::Domain { .. }
                )
            {
                r.kind = "constructor";
            }
            incoming.entry(r.to.clone()).or_default().push(r);
        }
        let mut builtins = sites.builtins.unwrap_or_default();
        builtins.sort_by_key(|s| s.name.span.start);
        builtins.dedup_by_key(|s| s.name.span);
        let mut index = Index {
            test_helpers: sites.test_helpers,
            documentation,
            project: self,
            symbols,
            incoming,
            builtins,
            problem,
            additional: extra.into_iter().map(|e| self.problem(e)).collect(),
            unused_modules: linked.unused_modules,
            qualified_refs: linked.qualified_refs,
            memory: analyses,
            requirements,
            mutations,
            authority,
        };
        if let Some(mut first) = index.problem.take() {
            index.annotate(&mut first);
            for mut issue in std::mem::take(&mut index.additional) {
                index.annotate(&mut issue);
                if issue.diagnostic != first.diagnostic
                    && !index
                        .additional
                        .iter()
                        .any(|p| p.diagnostic == issue.diagnostic)
                {
                    index.additional.push(issue);
                }
            }
            index.problem = Some(first);
        }
        if !partial && let Some(error) = index.problem.take() {
            return Err(error);
        }
        Ok((index, checked))
    }
}

fn storage_op(
    e: &ir::Expr,
    managed: &impl Fn(ir::Type) -> bool,
    library: &BTreeMap<usize, &str>,
) -> Option<&'static str> {
    use ir::{Collection as C, Kind as K, Target};
    Some(match &e.kind {
        K::Array(_) => "literal",
        K::Call {
            target: Target::Function(i),
            writes,
            ..
        } if library.contains_key(i) => match library[i] {
            "clear!" | "truncate!" if writes.first().is_some_and(|p| p.ty.exclusive()) => {
                "exclusiveWrite"
            }
            "clear!" => "possibleAllocation",
            _ => "possibleCopy",
        },
        K::Call {
            target: Target::Json(_) | Target::Host(ir::Host::CreateFile),
            ..
        } => "possibleAllocation",
        K::Call {
            target:
                Target::Host(
                    ir::Host::ReadFile
                    | ir::Host::ReadFileBytes
                    | ir::Host::ReadStdin
                    | ir::Host::ReadLine
                    | ir::Host::NetworkRequest,
                ),
            ..
        } => "allocate",
        K::Call {
            target: Target::Host(ir::Host::Standard(op)),
            ..
        } if op.allocates() => "allocate",
        K::Move(p) if managed(p.ty) => "move",
        K::Borrow(_) => "borrow",
        K::Get(p) if managed(p.ty) => "retain",
        K::Call {
            target: Target::Collection(op),
            args,
            ..
        } => match op {
            C::Allocate { .. } | C::Words | C::Elements(_) => "allocate",
            C::View | C::Slice => "view",
            C::Freeze => "reuse",
            C::PopOwned => "exclusiveWrite",
            C::Thaw => "possibleCopy",
            C::TrimLast | C::Write | C::Fill if matches!(args[0].ty,ir::Ty::Value(t) if t.exclusive()) => {
                "exclusiveWrite"
            }
            C::Append | C::TrimLast | C::Write => "possibleCopy",
            C::Fill => "possibleAllocation",
            _ => return None,
        },
        _ => return None,
    })
}
