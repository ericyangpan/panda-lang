//! Canonical contracts derive from the same resolved declarations and effect
//! expander as type checking. Source offsets and bodies are not contract data.
use super::{
    Problem, Project, Result,
    link::{Linked, Reference},
};
use crate::{
    Span,
    ast::{Access, Name, Type},
    check,
    effects::{Aliases, Effects},
    ir,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, PartialEq, Eq)]
pub(super) struct Parameter {
    pub name: String,
    pub access: &'static str,
    #[serde(rename = "type")]
    pub ty: String,
}

#[derive(Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Contract {
    Function {
        parameters: Vec<Parameter>,
        returns: String,
        fails: BTreeSet<String>,
        effects: Effects,
    },
    Effects {
        effects: Effects,
    },
    Record {
        fields: Vec<Parameter>,
    },
    Enum {
        variants: Vec<String>,
    },
    Script,
}

pub(super) struct Symbol {
    pub contract: Contract,
    pub public: bool,
    pub span: Span,
}

pub(super) struct Index<'a> {
    pub project: &'a Project,
    pub symbols: BTreeMap<String, Symbol>,
    pub incoming: BTreeMap<String, Vec<Reference>>,
    pub problem: Option<Problem>,
    pub memory: BTreeMap<String, Value>,
}

fn names(items: &[Name]) -> BTreeSet<String> {
    items.iter().map(|n| n.text.clone()).collect()
}

fn reference(refs: &mut Vec<Reference>, from: &str, name: &Name, kind: &'static str) {
    if name.text.contains('.') {
        refs.push(Reference {
            from: from.to_owned(),
            to: name.text.clone(),
            kind,
            span: name.span,
        });
    }
}

fn ty(ty: &Type, from: &str, refs: &mut Vec<Reference>) -> String {
    match ty {
        Type::Int => "Int".into(),
        Type::Bool => "Bool".into(),
        Type::Unit => "Unit".into(),
        Type::ArrayInt => "Array[Int]".into(),
        Type::BufferInt => "Buffer[Int]".into(),
        Type::ViewInt => "View[Int]".into(),
        Type::Named(n) => {
            reference(refs, from, n, "type");
            n.text.clone()
        }
        Type::Result(_, inner, errors) => {
            for n in errors {
                reference(refs, from, n, "type");
            }
            let inner = self::ty(inner, from, refs);
            format!(
                "Result[{inner}, {}]",
                names(errors).into_iter().collect::<Vec<_>>().join(" | ")
            )
        }
    }
}

fn contracts(
    project: &Project,
    linked: &Linked,
    refs: &mut Vec<Reference>,
) -> crate::diagnostic::Result<BTreeMap<String, Symbol>> {
    let ast = &linked.module;
    let mut aliases = Aliases::collect(ast)?;
    let mut symbols = BTreeMap::new();
    let mut add = |name: String, span: Span, contract: Contract| {
        symbols.insert(
            name,
            Symbol {
                span,
                public: linked.public.contains(&span.start),
                contract,
            },
        );
    };
    for (name, members) in &ast.effects {
        for n in members {
            reference(refs, &name.text, n, "effect");
        }
        add(
            name.text.clone(),
            name.span,
            Contract::Effects {
                effects: aliases.expand(members)?,
            },
        );
    }
    for r in &ast.records {
        let fields = r
            .fields
            .iter()
            .map(|(n, t)| Parameter {
                name: n.text.clone(),
                ty: ty(t, &r.name.text, refs),
                access: "value",
            })
            .collect();
        add(
            r.name.text.clone(),
            r.name.span,
            Contract::Record { fields },
        );
    }
    for e in &ast.enums {
        let variants = e
            .variants
            .iter()
            .map(|v| v.text.rsplit('.').next().unwrap().to_owned())
            .collect();
        add(
            e.name.text.clone(),
            e.name.span,
            Contract::Enum { variants },
        );
    }
    for f in &ast.functions {
        let id = check::key(f);
        let parameters = f
            .params
            .iter()
            .map(|p| Parameter {
                name: p.name.text.clone(),
                access: match p.access {
                    Access::Value => "value",
                    Access::Mut => "mut",
                    Access::Take => "take",
                },
                ty: ty(&p.ty, &id, refs),
            })
            .collect();
        let returns = ty(&f.result, &id, refs);
        for n in &f.fails {
            reference(refs, &id, n, "type");
        }
        for n in &f.effects {
            reference(refs, &id, n, "effect");
        }
        add(
            id,
            f.name.span,
            Contract::Function {
                parameters,
                returns,
                fails: names(&f.fails),
                effects: aliases.expand(&f.effects)?,
            },
        );
    }
    if let Some(first) = ast.script.first() {
        add(
            format!("{}.main.<script>", project.name),
            first.span,
            Contract::Script,
        );
    }
    Ok(symbols)
}

impl Project {
    /// Partial indexes expose declaration and free-call references during
    /// migrations. They never enter the build, execution or edit paths.
    pub(super) fn index(&self, partial: bool, memory: bool) -> Result<Index<'_>> {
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
        let symbols = contracts(self, &linked, &mut refs).map_err(|e| self.problem(e))?;
        let mut analyses = BTreeMap::new();
        match self.lower(&linked, true) {
            Ok(mut program) => {
                let functions = &linked.module.functions;
                let ids: Vec<_> = functions
                    .iter()
                    .map(check::key)
                    .chain([format!("{}.main.<script>", self.name)])
                    .collect();
                let managed = |ty: ir::Type| match ty {
                    ir::Type::Record(id) => program.records[id].scalars.iter().any(|t| t.managed()),
                    ir::Type::Outcome(id) => {
                        program.outcomes[id].scalars.iter().any(|t| t.managed())
                    }
                    _ => ty.managed(),
                };
                for (id, function) in ids
                    .iter()
                    .zip(program.functions.iter_mut().chain([&mut program.script]))
                {
                    let mut sites = vec![];
                    let mut counts = BTreeMap::new();
                    for expr in &mut function.body {
                        expr.visit_mut(&mut |e| {
                            if let ir::Kind::Call {
                                target: ir::Target::Function(i),
                                ..
                            } = e.kind
                                && functions[i].owner.is_some()
                            {
                                refs.push(Reference {
                                    from: id.clone(),
                                    to: ids[i].clone(),
                                    kind: "call",
                                    span: e.span,
                                });
                            }
                            if memory && let Some(op) = storage_op(e, &managed) {
                                *counts.entry(op).or_insert(0usize) += 1;
                                sites
                                    .push(json!({"operation":op,"location":self.location(e.span)}));
                            }
                        });
                    }
                    if memory {
                        analyses.insert(id.clone(),json!({
                            "measured":false, "sites":sites, "counts":counts,
                            "dropSlots":function.drops.len(),"viewBindings":function.view_sources.len(),
                            "mutableParameters":function.mutable_params.len(),
                            "runtimeAllocations":null,"copiedBytes":null,
                        }));
                    }
                }
            }
            Err(e) if partial => {
                problem.get_or_insert_with(|| self.problem(e));
            }
            Err(e) => return Err(self.problem(e)),
        }
        refs.sort_by_key(|r| (r.span.start, r.span.end, r.kind));
        refs.dedup_by(|a, b| {
            a.span == b.span && a.kind == b.kind && a.from == b.from && a.to == b.to
        });
        let mut incoming = BTreeMap::<String, Vec<Reference>>::new();
        for mut r in refs {
            let Some(target) = symbols.get(&r.to) else {
                continue;
            };
            if r.kind == "call" && matches!(target.contract, Contract::Record { .. }) {
                r.kind = "constructor";
            }
            incoming.entry(r.to.clone()).or_default().push(r);
        }
        Ok(Index {
            project: self,
            symbols,
            incoming,
            problem,
            memory: analyses,
        })
    }
}

fn storage_op(e: &ir::Expr, managed: &impl Fn(ir::Type) -> bool) -> Option<&'static str> {
    use ir::{Collection as C, Kind as K, Target};
    Some(match &e.kind {
        K::Array(_) => "allocate",
        K::Move(p) if managed(p.ty) => "move",
        K::Borrow(_) => "borrow",
        K::Get(p) if managed(p.ty) => "retain",
        K::Call {
            target: Target::Collection(op),
            args,
            ..
        } => match op {
            C::New => "allocate",
            C::View | C::Slice => "view",
            C::Freeze => "reuse",
            C::Thaw => "possibleCopy",
            C::Write | C::Fill if args[0].ty == ir::Ty::Value(ir::Type::BufferInt) => {
                "exclusiveWrite"
            }
            C::Write => "possibleCopy",
            C::Fill => "possibleAllocation",
            _ => return None,
        },
        _ => return None,
    })
}
