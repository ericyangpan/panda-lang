//! Navigation uses resolved declarations and references. Completion inserts
//! identifiers only, never arguments, effects, or field shorthand.
use super::*;
use crate::ast::Visibility;
use crate::check::BuiltinSite;
use crate::project::{
    capabilities::{CATALOG, instance_methods},
    index::{Contract, Index, contracts},
};
use std::ops::Range;

fn same_source(source: &Source, path: &Path) -> bool {
    source.path.file_name() == path.file_name() && normalize(&source.path) == path
}

fn member_range(text: &str, offset: usize) -> Option<Range<usize>> {
    let member = |c: char| unicode_ident::is_xid_continue(c) || matches!(c, '!' | '?');
    let before = text[..offset].trim_end_matches(member);
    if !before.ends_with('.')
        || before.ends_with("..")
        || before.rsplit('\n').next()?.trim_start().starts_with("use ")
    {
        return None;
    }
    let start = before.len();
    let suffix = text[offset..].trim_start_matches(member);
    Some(start..text.len() - suffix.len())
}

// Complete only the in-memory parse for the request. An unfinished member
// still needs a call node so the checker can resolve the whole receiver.
fn member_start(project: &mut Project, file: usize, member: Range<usize>) -> usize {
    let text = &mut project.sources[file].text;
    let Range { start, end } = member;
    let insertion = match (start == end, text[end..].starts_with(['(', '['])) {
        (true, true) => "member",
        (true, false) => "member()",
        (false, false) => "()",
        (false, true) => "",
    };
    if !insertion.is_empty() {
        text.insert_str(end, insertion);
        project.rebase();
    }
    start
}

// A partial module member cannot link. Replace only that token pair in the
// request snapshot and use the linker's actual import and visibility rules.
fn namespace_completion(
    project: &mut Project,
    file: usize,
    member: &Range<usize>,
    offset: usize,
) -> Option<Value> {
    use crate::lexer::{Kind, lex};
    let text = &project.sources[file].text;
    let before = &text[..member.start - 1];
    let qualifier = before
        .rsplit(|c: char| !unicode_ident::is_xid_continue(c))
        .next()?;
    if !names::identifier(qualifier)
        || !project.sources.iter().any(|s| {
            if s.module.is_empty() {
                s.package == qualifier
            } else {
                s.module.rsplit('.').next() == Some(qualifier)
            }
        })
    {
        return None;
    }
    let start = before.len() - qualifier.len();
    let tokens = lex(text).ok()?;
    let index = tokens
        .iter()
        .position(|t| t.span.start == start && t.kind == Kind::Word(qualifier))?;
    if index > 0 && matches!(tokens[index - 1].kind, Kind::Symbol("." | "@")) {
        return None;
    }
    let probe = "Completion";
    let original = text[start..member.end].to_owned();
    let qualifier = &original[..qualifier.len()];
    let prefix = &original[member.start - start..offset - start];
    project.sources[file]
        .text
        .replace_range(start..member.end, probe);
    project.rebase();
    let items = namespace_items(project, &project.sources[file], qualifier, prefix);
    if items.is_none() {
        project.sources[file]
            .text
            .replace_range(start..start + probe.len(), &original);
        project.rebase();
    }
    items
}

fn namespace_items(
    project: &Project,
    file: &Source,
    qualifier: &str,
    prefix: &str,
) -> Option<Value> {
    let linked = project.resolve_names(None, false).ok()?;
    let scope = linked.module.variant_imports.get(&file.base)?;
    let module = scope.iter().find(|id| {
        id.rsplit('.').next() == Some(qualifier)
            && project.sources.iter().any(|s| s.module_id() == **id)
    })?;
    let mut items = Candidates::new(prefix);
    let docs = project.documentation_by_name(&linked.module);
    let site = Span {
        start: file.base,
        end: file.base,
    };
    for (id, symbol) in contracts(&linked, &mut vec![]).ok()? {
        let Some((owner, name)) = id.rsplit_once('.') else {
            continue;
        };
        if owner != module
            || project.locate(symbol.span).0.module_id() != *module
            || symbol.visibility < linked.module.boundary(site, symbol.span)
        {
            continue;
        }
        let ty = match symbol.contract {
            Contract::Function { .. } => 3,
            Contract::Enum { .. } => 13,
            _ => 7,
        };
        let signature = symbol.contract.exported().signature(&id);
        items.insert(name, ty, documented(signature, &docs, &id));
        if let Contract::Enum { variants, .. } = symbol.contract {
            for variant in variants {
                let label = variant.split('(').next().unwrap();
                items.insert(
                    label,
                    20,
                    format!("{qualifier}.{variant} -> {qualifier}.{name}"),
                );
            }
        }
    }
    Some(items.list())
}

fn builtin_completion(site: &BuiltinSite, prefix: &str) -> Value {
    Value::Array(
        instance_methods(site.owner)
            .filter(|(name, _)| name.starts_with(prefix) && site.permits(name))
            .map(|(name, item)| json!({"label":name,"kind":2,"detail":item.method_display(site.packed)}))
            .collect(),
    )
}

fn kind(c: &Contract) -> u8 {
    match c {
        Contract::Function { .. } => 12,
        Contract::Record { .. } => 23,
        Contract::Constant { .. } => 14,
        Contract::Enum { .. } => 10,
        Contract::Interface { .. } => 11,
        _ => 5,
    }
}

fn at(index: &Index<'_>, offset: usize) -> Option<(String, Span)> {
    index
        .symbols
        .iter()
        .map(|(id, s)| (id, s.span))
        .chain(
            index
                .incoming
                .iter()
                .flat_map(|(id, refs)| refs.iter().map(move |r| (id, r.span))),
        )
        .filter(|(_, s)| s.start <= offset && offset <= s.end)
        .min_by_key(|(_, s)| (offset == s.end, s.end - s.start))
        .map(|(id, s)| (id.clone(), s))
}

fn display(index: &Index<'_>, source: &Source, id: &str) -> Option<String> {
    if let Some(item) = CATALOG.iter().find(|item| item.name == id) {
        return Some(item.display());
    }
    let symbol = index.symbols.get(id)?;
    let file = index.project.locate(symbol.span).0;
    let text = if file.bundle.is_some() || source.module_id() != file.module_id() {
        symbol.contract.exported().signature(id)
    } else {
        symbol.contract.signature(id)
    };
    Some(documented(text, &index.documentation, id))
}

fn documented(
    mut text: String,
    docs: &BTreeMap<String, crate::project::docs::Documentation>,
    id: &str,
) -> String {
    if let Some(doc) = docs.get(id).filter(|doc| !doc.text.is_empty()) {
        text.push_str("\n\n");
        text.push_str(&doc.text);
    }
    text
}

struct Candidates<'a> {
    prefix: &'a str,
    items: BTreeMap<String, Value>,
}

impl<'a> Candidates<'a> {
    fn new(prefix: &'a str) -> Self {
        Self {
            prefix,
            items: BTreeMap::new(),
        }
    }

    fn insert(&mut self, name: &str, kind: u8, detail: String) {
        if name.starts_with(self.prefix) && !name.contains(['.', ':', ' ']) {
            self.items.insert(
                name.to_owned(),
                json!({"label":name,"detail":detail,"kind":kind}),
            );
        }
    }

    fn list(self) -> Value {
        Value::Array(self.items.into_values().collect())
    }
}

fn completion(text: &str, offset: usize, semantic: Option<(&Index<'_>, &Source)>) -> Value {
    let before = text[..offset].rsplit('\n').next().unwrap();
    let token = before
        .rsplit(|c: char| !(unicode_ident::is_xid_continue(c) || ".!?".contains(c)))
        .next()
        .unwrap_or("");
    let (qualifier, prefix) = token.rsplit_once('.').unwrap_or(("", token));
    let imports: Vec<_> = text
        .lines()
        .filter_map(|line| line.strip_prefix("use "))
        .map(|s| s.split('#').next().unwrap().trim())
        .collect();
    let mut items = Candidates::new(prefix);
    if before.starts_with("use std.") && qualifier == "std" {
        for item in CATALOG.iter() {
            if let Some((module, _)) = item
                .name
                .strip_prefix("std.")
                .and_then(|n| n.split_once('.'))
            {
                items.insert(module, 9, format!("std.{module}"));
            }
        }
    }
    let matches = |id: &str, local: bool| {
        let (owner, _) = id.rsplit_once('.').unwrap_or(("", id));
        if qualifier.is_empty() {
            return local || imports.contains(&id);
        }
        (owner.rsplit('.').next() == Some(qualifier) && imports.contains(&owner))
            || (before.starts_with("use ") && owner == qualifier)
    };
    for item in CATALOG.iter() {
        if item.receiver.is_none() && matches(item.name, !item.name.contains('.')) {
            items.insert(
                item.name.rsplit('.').next().unwrap(),
                if item.kind == "function" { 3 } else { 7 },
                item.display(),
            );
        }
    }
    if let Some((index, file)) = semantic {
        let module = file.module_id();
        for (id, s) in &index.symbols {
            let original = index.project.locate(s.span).0;
            let local = original.module_id() == module;
            let available = local
                || s.visibility == Visibility::Public
                || (s.visibility == Visibility::Package && original.package == file.package);
            if available
                && !id.starts_with("std.")
                && matches(
                    id,
                    local && id.rsplit_once('.').map_or("", |p| p.0) == module,
                )
                && let Some(signature) = display(index, file, id)
            {
                items.insert(
                    id.rsplit('.').next().unwrap(),
                    if kind(&s.contract) == 12 { 3 } else { 7 },
                    signature,
                );
            }
        }
    }
    items.list()
}

impl Session {
    fn location(&self, project: &Project, span: Span) -> Value {
        let (file, span) = project.locate(span);
        let path = normalize(&file.path);
        let uri = self
            .documents
            .get(&path)
            .map(|doc| doc.uri.clone())
            .unwrap_or_else(|| file_uri(&path));
        json!({"uri":uri,"range":range(&file.text,span)})
    }

    pub(super) fn query(&self, method: &str, params: &Value) -> Option<Value> {
        let path = path(params["textDocument"]["uri"].as_str()?)?;
        let doc = self.documents.get(&path)?;
        if method == "textDocument/formatting" {
            if crate::parser::parse_at(&doc.text, 0, root(&path).is_some()).is_ok()
                && let Ok(pretty) = crate::format::format(&doc.text)
                && pretty != doc.text
            {
                return Some(
                    json!([{"range":range(&doc.text,Span{start:0,end:doc.text.len()}),"newText":pretty}]),
                );
            }
            return Some(json!([]));
        }
        let offset = if matches!(
            method,
            "textDocument/documentSymbol"
                | "textDocument/semanticTokens/full"
                | "panda/standardCalls"
        ) {
            0
        } else {
            byte(&doc.text, &params["position"])?
        };
        let mut snapshot = self.snapshot(&path).ok();
        let member = if method == "textDocument/completion"
            && let Some(project) = snapshot.as_mut()
            && let Some(range) = member_range(&doc.text, offset)
            && let Some(file) = project.sources.iter().position(|s| same_source(s, &path))
        {
            if let Some(items) = namespace_completion(project, file, &range, offset) {
                return Some(items);
            }
            Some(member_start(project, file, range))
        } else {
            None
        };
        let analysis = snapshot.as_ref().and_then(|p| {
            let file = p.sources.iter().find(|s| same_source(s, &path))?;
            Some((p.method_index(true, false).ok()?, file))
        });
        if matches!(
            method,
            "textDocument/semanticTokens/full" | "panda/standardCalls"
        ) {
            let calls_only = method == "panda/standardCalls";
            return Some(match analysis {
                Some((index, source)) => semantic::full(&index, source, calls_only),
                None if calls_only => json!([]),
                None => json!({"data":[]}),
            });
        }
        if method == "textDocument/completion" {
            if let Some(start) = member
                && let Some((index, file)) = &analysis
                && let Some(site) = index
                    .builtins
                    .iter()
                    .find(|site| site.name.span.start == file.base + start)
            {
                return Some(builtin_completion(site, &doc.text[start..offset]));
            }
            return Some(completion(
                &doc.text,
                offset,
                analysis.as_ref().map(|(i, s)| (i, *s)),
            ));
        }
        let Some((index, source)) = analysis else {
            return Some(Value::Null);
        };
        let project = index.project;
        if method == "textDocument/documentSymbol" {
            let items:Vec<_>=index.symbols.iter().filter(|(id,s)|!id.starts_with("std.") && project.locate(s.span).0.base==source.base)
                .map(|(id,s)|json!({"name":id,"kind":kind(&s.contract),"location":self.location(project,s.span)})).collect();
            return Some(Value::Array(items));
        }
        if let Some(site) = index.builtins.iter().find(|site| {
            (site.name.span.start..=site.name.span.end).contains(&(source.base + offset))
        }) && let Some((_, item)) =
            instance_methods(site.owner).find(|(name, _)| *name == site.name.text)
        {
            return Some(match method {
                "textDocument/definition" => Value::Null,
                "textDocument/references" => Value::Array(
                    index
                        .builtins
                        .iter()
                        .filter(|s| s.owner == site.owner && s.name.text == site.name.text)
                        .map(|s| self.location(project, s.name.span))
                        .collect(),
                ),
                _ => {
                    json!({"contents":{"kind":"plaintext","value":item.method_display(site.packed)},
                    "range":range(&doc.text,project.locate(site.name.span).1)})
                }
            });
        }
        let cursor = source.base + offset;
        let resolved = at(&index, cursor).or_else(|| {
            // Host calls have catalog contracts but no source declaration.
            // Use the same checked spans as semantic highlighting.
            if method != "textDocument/hover" {
                return None;
            }
            semantic::prelude_calls(&index, source)
                .find(|(_, span)| (span.start..=span.end).contains(&cursor))
                .map(|(name, span)| (name.to_owned(), span))
        });
        let Some((id, span)) = resolved else {
            return Some(Value::Null);
        };
        let target = index.symbols.get(&id).filter(|_| !id.starts_with("std."));
        let declaration = || target.map(|s| self.location(project, s.span));
        Some(match method{
            "textDocument/definition"=>declaration().unwrap_or(Value::Null),
            "textDocument/references"=>{
                let mut locations=vec![];
                if params["context"]["includeDeclaration"]==true && let Some(location)=declaration(){locations.push(location);}
                for reference in index.incoming.get(&id).into_iter().flatten(){
                    let location=self.location(project,reference.span);
                    if locations.last()!=Some(&location){locations.push(location);}
                }
                Value::Array(locations)
            }
            _=>display(&index,source,&id).map_or(Value::Null,|value|json!({"contents":{"kind":"plaintext","value":value},"range":range(&doc.text,project.locate(span).1)})),
        })
    }
}
