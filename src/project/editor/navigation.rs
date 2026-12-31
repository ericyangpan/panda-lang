//! Navigation uses resolved declarations and references. Completion inserts
//! identifiers only, never arguments, effects, or field shorthand.
use super::*;
use crate::ast::Visibility;
use crate::check::BuiltinSite;
use crate::project::{
    capabilities::{CATALOG, instance_methods},
    index::{Contract, Index},
};

fn same_source(source: &Source, path: &Path) -> bool {
    source.path.file_name() == path.file_name() && normalize(&source.path) == path
}

// Complete only the in-memory parse for the request. An unfinished member
// still needs a call node so the checker can resolve the whole receiver.
fn member_start(project: &mut Project, path: &Path, offset: usize) -> Option<usize> {
    let source = project.sources.iter_mut().find(|s| same_source(s, path))?;
    let text = &mut source.text;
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
    let end = text.len() - suffix.len();
    let insertion = match (start == end, suffix.starts_with(['(', '['])) {
        (true, true) => "member",
        (true, false) => "member()",
        (false, false) => "()",
        (false, true) => "",
    };
    if !insertion.is_empty() {
        text.insert_str(end, insertion);
        project.rebase();
    }
    Some(start)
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
    let mut text = if file.bundle.is_some() || source.module_id() != file.module_id() {
        symbol.contract.exported().signature(id)
    } else {
        symbol.contract.signature(id)
    };
    if let Some(docs) = index
        .documentation
        .get(id)
        .filter(|docs| !docs.text.is_empty())
    {
        text.push_str("\n\n");
        text.push_str(&docs.text);
    }
    Some(text)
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
    let mut items = BTreeMap::new();
    let mut add = |name: &str, kind: u8, detail: String| {
        if name.starts_with(prefix) && !name.contains(['.', ':', ' ']) {
            items.insert(
                name.to_owned(),
                json!({"label":name,"detail":detail,"kind":kind}),
            );
        }
    };
    if before.starts_with("use std.") && qualifier == "std" {
        for item in CATALOG.iter() {
            if let Some((module, _)) = item
                .name
                .strip_prefix("std.")
                .and_then(|n| n.split_once('.'))
            {
                add(module, 9, format!("std.{module}"));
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
            add(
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
                add(
                    id.rsplit('.').next().unwrap(),
                    if kind(&s.contract) == 12 { 3 } else { 7 },
                    signature,
                );
            }
        }
    }
    Value::Array(items.into_values().collect())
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
        let member = if method == "textDocument/completion" {
            snapshot
                .as_mut()
                .and_then(|p| member_start(p, &path, offset))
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
