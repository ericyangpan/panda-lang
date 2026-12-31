//! A semantic overlay for the editor's syntax grammar. Only colour names the
//! compiler resolved in this snapshot. Never send synthesized SDK spans.
use super::*;
use crate::project::{
    capabilities::{CATALOG, instance_methods},
    index::{Contract, Index},
};

const TYPES: &[&str] = &[
    "function",
    "method",
    "variable",
    "struct",
    "enum",
    "enumMember",
    "interface",
    "type",
];
const DECLARATION: usize = 1;
const READONLY: usize = 2;
const LIBRARY: usize = 4;

pub(super) fn provider() -> Value {
    json!({
        "legend": {
            "tokenTypes": TYPES,
            "tokenModifiers": ["declaration", "readonly", "defaultLibrary"],
        },
        "full": true,
    })
}

fn role(index: &Index<'_>, id: &str) -> Option<(&'static str, usize)> {
    if id.starts_with("std.") {
        let item = CATALOG.iter().find(|item| item.name == id)?;
        return Some((
            if item.kind == "function" {
                "function"
            } else {
                "type"
            },
            LIBRARY,
        ));
    }
    let symbol = index.symbols.get(id)?;
    let kind = match &symbol.contract {
        Contract::Function { .. } => {
            let owner = id.rsplit_once('.').map_or("", |(owner, _)| owner);
            if owner == index.project.locate(symbol.span).0.module_id() {
                "function"
            } else {
                "method"
            }
        }
        Contract::Constant { .. } => return Some(("variable", READONLY)),
        Contract::Enum { .. } => "enum",
        Contract::Interface { .. } => "interface",
        Contract::Record { .. } => "struct",
        Contract::Implementation { .. } => return None,
        _ => "type",
    };
    Some((kind, 0))
}

// Prelude host calls bypass import resolution. Their checked locations are
// recorded in the same body requirements reported by `panda inspect`.
pub(super) fn prelude_calls<'a>(
    index: &'a Index<'_>,
    source: &'a Source,
) -> impl Iterator<Item = (&'a str, Span)> {
    let file = source.path.to_string_lossy();
    index
        .requirements
        .values()
        .flat_map(|r| &r.calls)
        .filter_map(move |call| {
            let name = call["name"].as_str()?;
            let location = &call["location"];
            if name.contains('.')
                || location["file"].as_str()? != file
                || !CATALOG
                    .iter()
                    .any(|c| c.name == name && c.kind == "function")
            {
                return None;
            }
            let start = location["startByte"].as_u64()? as usize;
            let end = location["endByte"].as_u64()? as usize;
            Some((
                name,
                Span {
                    start: source.base + start,
                    end: source.base + end,
                },
            ))
        })
}

pub(super) fn full<'a>(index: &'a Index<'_>, source: &'a Source, calls_only: bool) -> Value {
    // Partial results are useful while editing but cannot certify an example.
    if calls_only && (index.problem.is_some() || !index.additional.is_empty()) {
        return json!([]);
    }
    let text = &source.text;
    let mut tokens = BTreeMap::new();
    let mut add = |span: Span, id: &'a str, kind: &str, modifiers| {
        if span.start < source.base || span.end > source.base + text.len() {
            return;
        }
        let start = span.start - source.base;
        let Some(raw) = text.get(start..span.end - source.base) else {
            return;
        };
        // Type spans can include a qualifier or an Invalid[Type] wrapper.
        // SDK code shares its anchor with a use/derive clause. Check the
        // spelling before attributing a compiler-generated reference to it.
        let raw = raw.trim_end_matches([']', ' ']);
        let name = raw.rsplit(['.', '[']).next().unwrap().trim_start();
        if name.is_empty()
            || name.contains(['\n', '\r'])
            || (kind != "enumMember" && crate::nfc(name) != id.rsplit('.').next().unwrap())
        {
            return;
        }
        let end = start + raw.len();
        let ty = TYPES.iter().position(|&t| t == kind).unwrap();
        tokens.insert(end - name.len(), (end, ty, modifiers, id));
    };
    if !calls_only {
        for (id, symbol) in &index.symbols {
            if !id.starts_with("std.")
                && let Some((kind, flags)) = role(index, id)
            {
                add(symbol.span, id, kind, flags | DECLARATION);
            }
        }
    }
    for (id, refs) in &index.incoming {
        if let Some((kind, flags)) = role(index, id) {
            for reference in refs {
                if calls_only
                    && !(flags == LIBRARY && kind == "function" && reference.kind == "call")
                {
                    continue;
                }
                let ty = if reference.kind == "variant" {
                    "enumMember"
                } else {
                    kind
                };
                add(reference.span, id, ty, flags);
            }
        }
    }
    for site in &index.builtins {
        if let Some((_, item)) =
            instance_methods(site.owner).find(|(name, _)| *name == site.name.text)
        {
            add(site.name.span, item.name, "method", LIBRARY);
        }
    }
    for (name, span) in prelude_calls(index, source) {
        add(span, name, "function", LIBRARY);
    }

    // The LSP encodes each start relative to the preceding start. Walk the
    // gaps once instead of rescanning the document prefix for every name.
    let mut data = Vec::new();
    let mut calls = Vec::new();
    let (mut line, mut column) = (0, 0);
    let mut previous = 0;
    for (start, (end, ty, modifiers, id)) in tokens {
        let gap = &text[previous..start];
        let lines = gap.bytes().filter(|&b| b == b'\n').count();
        let columns = gap.rsplit('\n').next().unwrap().encode_utf16().count();
        let length = text[start..end].encode_utf16().count();
        if calls_only {
            line += lines;
            column = if lines == 0 {
                column + columns
            } else {
                columns
            };
            calls.push(json!({"name":id,"range":{
                "start":{"line":line,"character":column},
                "end":{"line":line,"character":column+length}
            }}));
        } else {
            data.extend([lines, columns, length, ty, modifiers]);
        }
        previous = start;
    }
    if calls_only {
        Value::Array(calls)
    } else {
        json!({"data":data})
    }
}
