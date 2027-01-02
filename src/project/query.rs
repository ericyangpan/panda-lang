//! Tool responses use stable symbol names, locations and expanded contracts.
//! Reverse breadth-first traversal picks a shortest witness for each caller.
mod functions;
mod imports;
pub(super) use functions::same_example_tokens;
mod validators;
pub(super) use validators::{DependencyComparison, describe_change};

use super::{
    Problem, Project, Result,
    index::{Associated, Contract, Index, Mutation, Parameter, Protection},
    link::Reference,
};
use crate::{ast::Visibility, effects::Effects};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    fmt::Write,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Query {
    #[serde(rename = "declaration")]
    Inspect,
    Memory,
    Refs,
    Callers,
    Impact,
}

pub struct Answer {
    pub text: String,
    pub json: Value,
}

impl Mutation {
    fn report(&self, out: &mut String) -> Value {
        let parameters: Vec<_> = self
            .parameters
            .iter()
            .map(|(index, protection)| json!({"index": index, "protection": protection}))
            .collect();
        let mut data = json!({"parameters": parameters, "normalReturn": "commit"});
        out.push_str("Mutation  normal return commits changes");
        match self.result {
            crate::ir::Type::Outcome(_) => {
                data["returnedErr"] = json!("commit");
                out.push_str(", including a returned Err");
            }
            crate::ir::Type::Parameter(_) => {
                data["returnedErr"] = json!("commitIfResult");
                out.push_str(", including Err if specialized to Result");
            }
            _ => {}
        }
        if self.fails {
            data["escapingFailure"] = json!("preserve");
            out.push_str(". Escaping failure preserves mutable inputs");
        }
        out.push('\n');
        for (index, protection) in &self.parameters {
            let rule = match protection {
                Protection::RejectEscapeAfterWrite => {
                    "no failure may escape after an in-place write to this exclusive collection"
                }
                Protection::BySpecialization => "write protection depends on specialization",
                Protection::WriteBackOnReturn => continue,
            };
            writeln!(out, "Parameter {}  {rule}", index + 1).unwrap();
        }
        if self.external {
            data["externalEffects"] = json!("notRolledBack");
            out.push_str("External effects  never rolled back\n");
        }
        data
    }
}

fn parameters(items: &[Parameter]) -> String {
    let mut parts = Vec::new();
    let mut named = false;
    for p in items {
        if !named && p.label_required == Some(true) {
            parts.push("*".to_string());
            named = true;
        }
        let mut text = String::new();
        if p.access != "value" {
            write!(text, "{} ", p.access).unwrap();
        }
        write!(text, "{}: {}", p.name, p.ty).unwrap();
        if let Some(default) = &p.default {
            write!(text, " = {default}").unwrap();
        }
        parts.push(text);
    }
    parts.join(", ")
}

fn list(set: &BTreeSet<String>) -> String {
    set.iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn effect_bindings(
    map: &std::collections::BTreeMap<String, Associated>,
) -> Vec<(&String, &Associated)> {
    map.iter()
        .filter(|(_, v)| matches!(v, Associated::Effects { .. }))
        .collect()
}

/// JSON Pointers into the exported snapshots. Descend through named fields
/// only while both sides still identify the same field at that index.
/// Comparing shifted records positionally would invent default changes.
fn changed_paths(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(left), Value::Object(right)) => {
            for key in left.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
                let escaped = key.replace('~', "~0").replace('/', "~1");
                let next = format!("{path}/{escaped}");
                match (left.get(key), right.get(key)) {
                    (Some(x), Some(y)) => changed_paths(x, y, &next, out),
                    _ => out.push(next),
                }
            }
        }
        (Value::Array(left), Value::Array(right))
            if left.len() == right.len()
                && (path == "/parameters"
                    || left.iter().zip(right).all(|(x, y)| {
                        x.get("name").is_some() && x.get("name") == y.get("name")
                    })) =>
        {
            for (i, (x, y)) in left.iter().zip(right).enumerate() {
                changed_paths(x, y, &format!("{path}/{i}"), out);
            }
        }
        _ => out.push(path.to_owned()),
    }
}

impl Contract {
    pub(super) fn exported(&self) -> Self {
        match self {
            Self::Record {
                generics,
                init,
                fields,
            } => Self::Record {
                generics: generics.clone(),
                init: if *init == Visibility::Public {
                    *init
                } else {
                    Visibility::Private
                },
                fields: fields
                    .iter()
                    .filter(|f| f.visibility == Visibility::Public)
                    .cloned()
                    .collect(),
            },
            _ => self.clone(),
        }
    }

    fn effects(&self) -> Option<&Effects> {
        match self {
            Self::Effects { effects } | Self::Function { effects, .. } => effects.as_ref(),
            _ => None,
        }
    }

    fn unresolved(&self) -> bool {
        matches!(
            self,
            Self::Effects { effects: None } | Self::Function { effects: None, .. }
        )
    }

    pub(super) fn signature(&self, id: &str) -> String {
        let name = |vars: &Vec<String>| {
            if vars.is_empty() {
                id.to_string()
            } else {
                format!("{id}[{}]", vars.join(", "))
            }
        };
        let bindings = |values: &std::collections::BTreeMap<String, Associated>| {
            if values.is_empty() {
                return String::new();
            }
            let members = values
                .iter()
                .map(|(n, b)| match b {
                    Associated::Alias { ty: None } => format!("alias {n}"),
                    Associated::Alias { ty: Some(t) } => format!("alias {n} = {t}"),
                    Associated::Errors { fails } if fails.is_empty() => format!("errors {n}"),
                    Associated::Errors { fails } => format!("errors {n} = {}", list(fails)),
                    Associated::Effects {
                        within: Some(bound),
                        ..
                    } => format!("effects {n} within {}", list(bound)),
                    Associated::Effects {
                        effects: Some(e), ..
                    } if !e.is_empty() => format!("effects {n} = {}", list(e)),
                    Associated::Effects { .. } => format!("effects {n} = ()"),
                })
                .collect::<Vec<_>>();
            format!(" [{}]", members.join(", "))
        };
        match self {
            Self::Interface {
                within,
                methods,
                associated,
                type_level,
            } => {
                let prefix = if *type_level {
                    "interface type"
                } else {
                    "interface"
                };
                let ceiling = if within.is_empty() {
                    String::new()
                } else {
                    format!(" within {}", list(within))
                };
                format!(
                    "{prefix} {id}{ceiling}{} ({})",
                    bindings(associated),
                    list(methods)
                )
            }
            Self::Implementation {
                type_level,
                associated,
                derived,
                wire_fields,
                ..
            } => {
                let prefix = if *type_level { "extend type" } else { "extend" };
                let mut s = format!("{prefix} {id}{}", bindings(associated));
                if *derived {
                    let fields = wire_fields
                        .iter()
                        .map(|field| {
                            let default = field
                                .default
                                .as_ref()
                                .map_or(String::new(), |v| format!(" = {v}"));
                            format!("{}: {}{default}", field.parameter.name, field.parameter.ty)
                        })
                        .collect::<Vec<_>>();
                    write!(s, " derive [{}]", fields.join(", ")).unwrap();
                }
                s
            }
            Self::Function {
                receiver_generics,
                generics,
                bounds,
                requirement: _,
                parameters: params,
                returns,
                fails,
                effects,
                forbids,
            } => {
                let vars = generics
                    .iter()
                    .map(|n| {
                        bounds
                            .get(n)
                            .map_or_else(|| n.clone(), |v| format!("{n}: {v}"))
                    })
                    .collect();
                let mut signature = name(&vars);
                if !receiver_generics.is_empty()
                    && let Some(point) = id.rfind('.')
                {
                    signature.insert_str(point, &format!("[{}]", receiver_generics.join(", ")));
                }
                let mut s = format!("fn {signature}({}) -> {returns}", parameters(params));
                if !fails.is_empty() {
                    write!(s, " fails {}", list(fails)).unwrap();
                }
                match effects {
                    Some(set) if !set.is_empty() => write!(s, " uses {}", list(set)).unwrap(),
                    None => s.push_str(" uses <unresolved>"),
                    _ => {}
                }
                if !forbids.is_empty() {
                    write!(s, " forbids {}", list(forbids)).unwrap();
                }
                s
            }
            Self::Constant { ty, value } => format!("const {id}: {ty} = {value}"),
            Self::Record {
                generics,
                init,
                fields,
            } => {
                let mut parts = vec![];
                if *init != Visibility::Private {
                    parts.push(format!("{}init", init.prefix()));
                }
                for field in fields {
                    let text = parameters(std::slice::from_ref(&field.parameter));
                    let default = field
                        .default
                        .as_ref()
                        .map(|d| format!(" = {d}"))
                        .unwrap_or_default();
                    parts.push(format!("{}{text}{default}", field.visibility.prefix()));
                }
                format!("type {}({})", name(generics), parts.join(", "))
            }
            Self::Enum { generics, variants } => {
                format!("type {} = {}", name(generics), variants.join(" | "))
            }
            Self::Domain {
                nominal,
                base,
                validator,
            } => {
                let keyword = if *nominal { "type" } else { "alias" };
                let check = validator
                    .as_ref()
                    .map_or_else(String::new, |p| format!(" where {p}(@)"));
                format!("{keyword} {id} = {base}{check}")
            }
            Self::Restrictions { forbids } => format!("restrictions {id} = {}", list(forbids)),
            Self::Errors { fails } => format!("errors {id} = {}", list(fails)),
            Self::Effects { effects } => format!(
                "effects {id} = {}",
                effects
                    .as_ref()
                    .map(list)
                    .unwrap_or_else(|| "<unresolved>".into())
            ),
        }
    }
}

impl Index<'_> {
    pub(super) fn id(&self, name: &str) -> Result<&str> {
        let normalized = crate::nfc(name);
        let accepts = |id: &str| {
            if id.contains(" as ") && !name.contains(" as ") {
                return false;
            }
            let file = self.project.locate(self.symbols[id].span).0;
            if file.bundle.is_some() && self.symbols[id].visibility != Visibility::Public {
                return false;
            }
            let components = if self.project.packages.is_empty() {
                0
            } else {
                file.module_id().split('.').count()
            };
            crate::identifier::matches_qualifiers(id, name, components)
        };
        if let Some((id, _)) = self.symbols.get_key_value(normalized.as_ref())
            && accepts(id)
        {
            return Ok(id);
        }
        let suffix = format!(".{normalized}");
        let matches: Vec<_> = self
            .symbols
            .keys()
            .filter(|id| id.ends_with(&suffix) && accepts(id))
            .map(String::as_str)
            .collect();
        match matches.as_slice() {
            [id] => Ok(id),
            [] => {
                let message = match super::capabilities::CATALOG
                    .iter()
                    .find(|item| item.name == name)
                {
                    Some(item) => {
                        let kind = if item.receiver.is_some() {
                            "method"
                        } else {
                            item.kind
                        };
                        let quote = if name.ends_with(['?', '!']) { "'" } else { "" };
                        format!(
                            "'{name}' is a built-in {kind}. Run panda capabilities {quote}{name}{quote} to see its contract"
                        )
                    }
                    None => format!("unknown symbol '{name}'"),
                };
                Err(Problem::input(&self.project.root, message))
            }
            _ => Err(Problem::input(
                &self.project.root,
                format!("ambiguous symbol '{name}', choose {}", matches.join(", ")),
            )),
        }
    }

    // Standard declarations are public to importers. Their synthetic spans
    // belong to the importing file, which must not re-export them.
    fn inspect_visibility(&self, id: &str) -> Visibility {
        if id.starts_with("std.") {
            Visibility::Public
        } else {
            self.symbols[id].visibility
        }
    }

    fn symbol(&self, id: &str, public_only: bool) -> Value {
        let symbol = &self.symbols[id];
        let visibility = self.inspect_visibility(id);
        let mut data = json!({"name":id,"public":visibility == Visibility::Public, "visibility":visibility,"contract":symbol.contract,"location":self.project.location(symbol.span)});
        if self.project.locate(symbol.span).0.bundle.is_some() {
            data["contract"] = json!(symbol.contract.exported());
        }
        if let Some(doc) = self.documentation.get(id) {
            if !doc.text.is_empty() {
                data["documentation"] = json!(doc.text);
            }
            for (name, (access, detail)) in &doc.members {
                if !public_only || *access == Visibility::Public {
                    data["memberDocumentation"][name] = json!(detail);
                }
            }
        }
        data
    }

    fn reference(&self, r: &Reference) -> Value {
        json!({"from":r.from,"to":r.to,"kind":r.kind,"location":self.project.location(r.span)})
    }

    fn impact_reference(&self, r: &Reference, depth: usize) -> Value {
        let mut item = self.reference(r);
        item["depth"] = json!(depth);
        item
    }

    fn affected<'a>(&'a self, name: &'a str) -> Vec<(&'a Reference, usize)> {
        let mut queue = VecDeque::from([(name, 0)]);
        let mut seen = BTreeSet::from([name]);
        let mut result = vec![];
        while let Some((id, depth)) = queue.pop_front() {
            for r in self.incoming.get(id).into_iter().flatten() {
                if r.kind != "import" && seen.insert(&r.from) {
                    result.push((r, depth + 1));
                    queue.push_back((&r.from, depth + 1));
                }
            }
        }
        result
    }

    pub(super) fn annotate(&self, problem: &mut Problem) {
        if let Some(id) = problem.diagnostic.get("callee").and_then(Value::as_str)
            && problem.diagnostic.get("callSignature").is_none()
            && !id.starts_with("std.")
            && let Some(symbol) = self.symbols.get(id)
            && matches!(symbol.contract, Contract::Function { .. })
        {
            let signature = symbol.contract.signature(id);
            writeln!(problem.rendered, "  signature: {signature}").unwrap();
            problem.diagnostic["callSignature"] = Value::String(signature);
        }
        if self.project.packages.is_empty() {
            return;
        }
        if let Some(id) = problem.diagnostic["enclosingFunction"]["name"].as_str() {
            let affected = self
                .affected(id)
                .into_iter()
                .map(|(r, depth)| self.impact_reference(r, depth))
                .collect();
            problem.diagnostic["reviewImpact"] = Value::Array(affected);
        }
    }

    fn answer(&self, mut text: String, mut data: Value) -> Answer {
        let diagnostics: Vec<_> = self
            .problem
            .iter()
            .chain(&self.additional)
            .map(|p| &p.diagnostic)
            .collect();
        for p in self.problem.iter().chain(&self.additional) {
            writeln!(text, "\nPartial analysis\n{}", p.rendered.trim_end()).unwrap();
        }
        data["version"] = json!(1);
        data["ok"] = json!(true);
        data["checked"] = json!(self.problem.is_none());
        data["diagnostics"] = json!(diagnostics);
        Answer {
            text: text.trim_end().to_string(),
            json: data,
        }
    }
}

impl Project {
    /// A diagnostic snapshot is read-only. Syntax errors in separate files
    /// are independent. Ill-formed declarations block dependent analysis.
    pub fn diagnostics(&self) -> Vec<Problem> {
        let mut problems: Vec<Problem> = match self.index(true, false) {
            Ok(index) => index.problem.into_iter().chain(index.additional).collect(),
            Err(problem) => {
                let syntax: Vec<_> = self
                    .sources
                    .iter()
                    .filter(|s| s.bundle.is_none())
                    .filter_map(|s| {
                        crate::parser::parse_at(&s.text, s.base, !self.packages.is_empty()).err()
                    })
                    .take(crate::check::MAX_DIAGNOSTICS)
                    .map(|e| self.problem(e))
                    .collect();
                if syntax.len() > 1 {
                    syntax
                } else {
                    vec![problem]
                }
            }
        };
        imports::complete(self, &mut problems);
        problems
    }

    pub fn diagnose(&self) -> Result<()> {
        match self.index(true, false)?.problem {
            Some(problem) => Err(problem),
            None => Ok(()),
        }
    }

    /// A failed project check can still show which callers to review before
    /// changing a declaration. Never treat a partial index as success.
    pub fn query(&self, query: Query, name: &str) -> Result<Answer> {
        let index = match query {
            Query::Inspect | Query::Memory => {
                self.method_index(query != Query::Memory, query == Query::Memory)?
            }
            _ => self.index(true, false)?,
        };
        if let Some((_, c)) = crate::identifier::ignorable(name) {
            return Err(Problem::input(
                &self.root,
                format!(
                    "default-ignorable character U+{:04X} in symbol name",
                    c as u32
                ),
            ));
        }
        let id = index.id(name)?;
        let symbol = &index.symbols[id];
        let mut out = String::new();
        let mut data = json!({"view":query, "symbol":index.symbol(id, false)});
        writeln!(
            out,
            "{}{}  {}",
            index.inspect_visibility(id).prefix(),
            if self.locate(symbol.span).0.bundle.is_some() {
                symbol.contract.exported().signature(id)
            } else {
                symbol.contract.signature(id)
            },
            self.describe(symbol.span)
        )
        .unwrap();
        if let Some(text) = data["symbol"]["documentation"].as_str() {
            writeln!(out, "{text}").unwrap();
        }
        match query {
            Query::Inspect | Query::Memory => {
                if index.problem.is_none()
                    && let Some(needs) = index.requirements.get(id)
                {
                    data["bodyRequirements"] = json!(needs);
                    let label = if needs.effects.is_empty() {
                        "none".to_string()
                    } else {
                        list(&needs.effects)
                    };
                    writeln!(out, "Required by calls  {label}").unwrap();
                    if let Some(mutation) = index.mutations.get(id) {
                        data["mutation"] = mutation.report(&mut out);
                    }
                    let mut calls = vec![];
                    let mut methods = BTreeSet::new();
                    for site in index.builtins.iter().filter(|s| s.caller == id) {
                        if let Some((_, item)) = super::capabilities::instance_methods(site.owner)
                            .find(|(method, _)| *method == site.name.text)
                        {
                            methods.insert(item.name);
                            calls.push(json!({
                                "name":item.name, "receiver":site.receiver,
                                "location":self.location(site.name.span)
                            }));
                        }
                    }
                    if !calls.is_empty() {
                        data["builtinCalls"] = Value::Array(calls);
                        writeln!(
                            out,
                            "Built-in methods  {}",
                            methods.into_iter().collect::<Vec<_>>().join(", ")
                        )
                        .unwrap();
                    }
                }
                if index.problem.is_none()
                    && let Some(host) = index.authority.report(id)
                {
                    data["hostRequirements"] = host.json(self);
                    writeln!(
                        out,
                        "Host requirements  {}",
                        if !host.effects.is_empty() {
                            list(&host.effects)
                        } else if host.has_native() {
                            "native".to_owned()
                        } else {
                            "none".to_owned()
                        }
                    )
                    .unwrap();
                    for path in host.lines() {
                        writeln!(out, "{path}").unwrap();
                    }
                }
                if query == Query::Memory {
                    let analysis = index.memory.get(id).ok_or_else(|| {
                        Problem::input(&self.root, "memory inspection requires a function")
                    })?;
                    data["memory"] = analysis.clone();
                    writeln!(out, "Static storage operations").unwrap();
                    for site in analysis["sites"].as_array().unwrap() {
                        let loc = &site["location"];
                        writeln!(
                            out,
                            "  {}  {}  bytes {}..{}",
                            site["operation"].as_str().unwrap(),
                            loc["file"].as_str().unwrap(),
                            loc["startByte"],
                            loc["endByte"]
                        )
                        .unwrap();
                    }
                    writeln!(out,"{} cleanup slots, {} view bindings\nRuntime allocations and copied bytes require --profile memory.",analysis["dropSlots"],analysis["viewBindings"]).unwrap();
                }
            }
            Query::Refs | Query::Callers => {
                let refs: Vec<_> = index
                    .incoming
                    .get(id)
                    .into_iter()
                    .flatten()
                    .filter(|r| query == Query::Refs || matches!(r.kind, "call" | "constructor"))
                    .collect();
                for r in &refs {
                    writeln!(out, "  {}  {}  {}", r.from, r.kind, self.describe(r.span)).unwrap();
                }
                data["references"] =
                    Value::Array(refs.into_iter().map(|r| index.reference(r)).collect());
            }
            Query::Impact => {
                let mut affected = vec![];
                for (r, depth) in index.affected(id) {
                    writeln!(
                        out,
                        "  {depth}  {} via {}  {}",
                        r.from,
                        r.to,
                        self.describe(r.span)
                    )
                    .unwrap();
                    affected.push(index.impact_reference(r, depth));
                }
                data["affected"] = Value::Array(affected);
            }
        }
        Ok(index.answer(out, data))
    }

    pub fn documentation(&self) -> Result<Answer> {
        let index = self.index(false, false)?;
        let mut out = format!("# {}\n", self.name);
        let mut symbols = vec![];
        let mut module = None;
        for (id, symbol) in &index.symbols {
            let (file, _) = self.locate(symbol.span);
            if file.package != self.name || symbol.visibility != Visibility::Public {
                continue;
            }
            if module != Some(file.module.as_str()) {
                module = Some(&file.module);
                let module = if file.module.is_empty() {
                    &self.name
                } else {
                    &file.module
                };
                writeln!(out, "\n## `{module}`").unwrap();
            }
            let contract = symbol.contract.exported();
            writeln!(out, "\n- `{}`", contract.signature(id)).unwrap();
            let mut data = index.symbol(id, true);
            if let Some(text) = data["documentation"].as_str() {
                for line in text.lines() {
                    writeln!(out, "  {line}").unwrap();
                }
            }
            if let Some(members) = data["memberDocumentation"].as_object() {
                for (field, text) in members {
                    writeln!(
                        out,
                        "  - `{field}` {}",
                        text.as_str().unwrap().replace('\n', "\n    ")
                    )
                    .unwrap();
                }
            }
            data["contract"] = json!(contract);
            symbols.push(data);
        }
        if symbols.is_empty() {
            out.push_str("\nNo public declarations.\n");
        }
        Ok(index.answer(out, json!({"package":self.name,"symbols":symbols})))
    }

    pub fn diff(&self, baseline: &Project, effects_only: bool) -> Result<Answer> {
        let old = baseline.index(false, false)?;
        let new = self.index(true, false)?;
        self.diff_indices(baseline, &old, &new, effects_only)
    }

    /// Compare the same source snapshots used for the surrounding analysis.
    pub(super) fn diff_indices(
        &self,
        baseline: &Project,
        old: &Index<'_>,
        new: &Index<'_>,
        effects_only: bool,
    ) -> Result<Answer> {
        if self.name != baseline.name {
            return Err(Problem::input(
                &self.root,
                "expected the same root package name in both projects",
            ));
        }
        let mut changes = vec![];
        let mut out = String::new();
        let mut dependencies = None;
        let names: BTreeSet<_> = old.symbols.keys().chain(new.symbols.keys()).collect();
        for id in names {
            let before = old
                .symbols
                .get(id)
                .filter(|s| s.visibility == Visibility::Public)
                .map(|s| s.contract.exported());
            let after = new
                .symbols
                .get(id)
                .filter(|s| s.visibility == Visibility::Public)
                .map(|s| s.contract.exported());
            let (before, after) = (before.as_ref(), after.as_ref());
            let host = |c: Option<&Contract>| match c {
                Some(Contract::Function {
                    effects: Some(set), ..
                }) => !set.is_empty(),
                Some(Contract::Implementation { .. }) => true,
                _ => false,
            };
            let checked = new.problem.is_none()
                && (host(before)
                    || host(after)
                    || old.authority.has_native_binding
                    || new.authority.has_native_binding);
            let old_host = if checked && before.is_some() {
                old.authority.report(id)
            } else {
                None
            }
            .unwrap_or_default();
            let new_host = if checked && after.is_some() {
                new.authority.report(id)
            } else {
                None
            }
            .unwrap_or_default();
            let compare_hosts = checked
                && (host(before) || host(after) || old_host.has_native() || new_host.has_native());
            let host_changed = compare_hosts && old_host.differs(&new_host);
            let ceilings_changed = matches!((before,after),
                (Some(Contract::Interface{within:a,associated:x,..}),Some(Contract::Interface{within:b,associated:y,..}))
                    if a!=b || effect_bindings(x)!=effect_bindings(y))
                || matches!((before,after),
                (Some(Contract::Implementation{associated:x,..}),Some(Contract::Implementation{associated:y,..})) if effect_bindings(x)!=effect_bindings(y));
            let validator_changes = match (before, after) {
                (
                    Some(Contract::Domain {
                        validator: Some(a), ..
                    }),
                    Some(Contract::Domain {
                        validator: Some(b), ..
                    }),
                ) if !effects_only && new.problem.is_none() && a == b => dependencies
                    .get_or_insert_with(|| DependencyComparison::new(old, new))
                    .changes(a),
                _ => vec![],
            };
            if before == after && !host_changed && validator_changes.is_empty() {
                continue;
            }
            let empty = Effects::new();
            let a = before.and_then(Contract::effects).unwrap_or(&empty);
            let b = after.and_then(Contract::effects).unwrap_or(&empty);
            let known = !after.is_some_and(Contract::unresolved);
            if effects_only && known && a == b && !host_changed && !ceilings_changed {
                continue;
            }
            let added = known.then(|| b.difference(a).collect::<Vec<_>>());
            let removed = known.then(|| a.difference(b).collect::<Vec<_>>());
            let kind = if before.is_none() {
                "added"
            } else if after.is_none() {
                "removed"
            } else {
                "changed"
            };
            let previous = old.affected(id);
            let current = new.affected(id);
            let affected: BTreeSet<_> = previous
                .iter()
                .chain(&current)
                .map(|(r, _)| &r.from)
                .collect();
            writeln!(out, "{kind} {id}").unwrap();
            if let Some(c) = before {
                writeln!(out, "  - {}", c.signature(id)).unwrap();
            }
            if let Some(c) = after {
                writeln!(out, "  + {}", c.signature(id)).unwrap();
            }
            for edge in &validator_changes {
                writeln!(out, "  validator {}", describe_change(edge)).unwrap();
            }
            for name in &affected {
                writeln!(out, "  affects {name}").unwrap();
            }
            let mut change = json!({
                "name":id,"kind":kind,"before":before,"after":after,
                "addedEffects":added,"removedEffects":removed,"affected":affected,
                "beforeSites":previous.iter().map(|&(r,d)|old.impact_reference(r,d)).collect::<Vec<_>>(),
                "afterSites":current.iter().map(|&(r,d)|new.impact_reference(r,d)).collect::<Vec<_>>(),
            });
            if kind == "changed" {
                let mut paths = vec![];
                changed_paths(&change["before"], &change["after"], "", &mut paths);
                if !paths.is_empty() {
                    change["changedPaths"] = json!(paths);
                }
            }
            if before.is_some() {
                change["beforeLocation"] = baseline.location(old.symbols[id].span);
            }
            if after.is_some() {
                change["afterLocation"] = self.location(new.symbols[id].span);
            }
            if !validator_changes.is_empty() {
                change["validatorChanges"] = Value::Array(validator_changes);
            }
            if compare_hosts {
                new_host.delta(self, &old_host, baseline, &mut change);
                for line in new_host.lines() {
                    writeln!(out, "{line}").unwrap();
                }
            }
            changes.push(change);
        }
        if changes.is_empty() {
            out.push_str(if new.problem.is_some() {
                "No public contract changes found in partial analysis."
            } else {
                "No public contract changes."
            });
        }
        let mut data = json!({"changes":changes});
        if new.problem.is_none() {
            let (a, b) = (old.authority.entry(), new.authority.entry());
            let kind = match (a.is_some(), b.is_some()) {
                (false, true) => "added",
                (true, false) => "removed",
                _ => "changed",
            };
            let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
            if a.differs(&b) || (!effects_only && kind != "changed") {
                let delta = &mut data["entryHostChange"];
                b.delta(self, &a, baseline, delta);
                delta["kind"] = json!(kind);
                writeln!(out, "\nEntry host requirements {kind}").unwrap();
                for line in a.lines() {
                    writeln!(out, "- {line}").unwrap();
                }
                for line in b.lines() {
                    writeln!(out, "+ {line}").unwrap();
                }
            }
        }
        Ok(new.answer(out, data))
    }
}
