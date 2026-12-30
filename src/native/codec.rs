//! Fuse a standard JSON wrapper only when its entire value graph is built-in
//! or derived for that direction. The checked body remains the authoritative
//! fallback for errors, including which path and which limit failed first.
use crate::ir::{Expr, Function, JsonDirection, Kind, Module, Record, Target, Type};
use crate::json::Op;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Plan {
    entries: BTreeMap<usize, JsonDirection>,
    records: BTreeSet<(usize, JsonDirection)>,
}

// Match the two checked unary calls in the generated wrapper, rather
// than a source name or the signature of a user's implementation.
fn unary(expr: &Expr) -> Option<(Target, &Expr)> {
    let Kind::Try(inner) = &expr.kind else {
        return None;
    };
    let Kind::Call {
        target,
        args,
        writes,
    } = &inner.kind
    else {
        return None;
    };
    let [arg] = args.as_slice() else { return None };
    writes.is_empty().then_some((*target, arg))
}

fn wrapper(f: &Function) -> Option<(JsonDirection, Type)> {
    let [body] = f.body.as_slice() else {
        return None;
    };
    if !f.fails || f.params.len() != 1 || !f.mutable_params.is_empty() || !f.effects.is_empty() {
        return None;
    }
    let (outer, inner) = unary(body)?;
    let (inner, arg) = unary(inner)?;
    let (Kind::Get(p) | Kind::Move(p) | Kind::Borrow(p)) = arg.kind else {
        return None;
    };
    if p.slot != 0 || p.offset != 0 || p.ty != f.locals[0] {
        return None;
    }
    match (outer, inner) {
        (Target::Function(_), Target::Json(Op::Validate)) => {
            Some((JsonDirection::Decode, f.result))
        }
        (Target::Json(Op::CheckEncoding), Target::Function(_)) => {
            Some((JsonDirection::Encode, p.ty))
        }
        _ => None,
    }
}

// A nested manual codec, conversion or refinement has semantics beyond
// the layout. Validate every edge before emitting a single implementation.
fn supported_layouts(
    module: &Module,
    ty: Type,
    direction: JsonDirection,
) -> Option<Vec<(usize, JsonDirection)>> {
    let mut pending = vec![ty];
    let mut seen = HashSet::new();
    let mut records = vec![];
    while let Some(t) = pending.pop() {
        if !seen.insert(t) {
            continue;
        }
        match t {
            Type::Int
            | Type::Bool
            | Type::Text
            | Type::Decimal
            | Type::Float
            | Type::ArrayInt
            | Type::ArrayText => {}
            Type::Array(i) => pending.push(module.elements[i]),
            Type::Record(i) | Type::Choice(i)
                if module
                    .json_layouts
                    .get(&i)
                    .is_some_and(|l| l.directions.contains(&direction)) =>
            {
                records.push((i, direction));
                let record = &module.records[i];
                if let Some(map) = module.json_layouts[&i].map {
                    pending.push(map.value);
                } else if record.tagged {
                    pending.push(record.fields[0].ty);
                } else {
                    pending.extend(record.fields.iter().map(|f| f.ty));
                }
            }
            _ => return None,
        }
    }
    Some(records)
}

impl Plan {
    pub(super) fn for_module(module: &Module) -> Self {
        let mut plan = Self::default();
        if !module.hosts.contains(&crate::ir::Host::Json) {
            return plan;
        }
        for (id, f) in module.functions.iter().enumerate() {
            let Some((direction, ty)) = wrapper(f) else {
                continue;
            };
            if let Some(records) = supported_layouts(module, ty, direction) {
                plan.records.extend(records);
                plan.entries.insert(id, direction);
            }
        }
        plan
    }

    pub(super) fn definitions(&self, module: &Module, out: &mut String) {
        if self.entries.values().any(|d| *d == JsonDirection::Decode) {
            out.push_str(include_str!("json_decode.rs"));
        }
        if self.entries.values().any(|d| *d == JsonDirection::Encode) {
            out.push_str(include_str!("json_encode.rs"));
        }
        for &(id, direction) in &self.records {
            let record = &module.records[id];
            if let Some(map) = module.json_layouts[&id].map {
                match direction {
                    JsonDirection::Encode => map_encoder(id, out),
                    JsonDirection::Decode => {
                        let insert = map.insert.expect("verified map insertion");
                        map_decoder(id, insert, &module.functions[insert], out);
                    }
                }
                continue;
            }
            match (record.tagged, direction) {
                (false, JsonDirection::Encode) => encoder(id, record, out),
                (false, JsonDirection::Decode) => {
                    decoder(id, record, &module.json_layouts[&id], out)
                }
                (true, JsonDirection::Encode) => option_encoder(id, out),
                (true, JsonDirection::Decode) => option_decoder(id, out),
            }
        }
    }

    pub(super) fn entry(&self, id: usize, f: &Function, out: &mut String) {
        match self.entries.get(&id) {
            Some(JsonDirection::Decode) => {
                out.push_str(
                    "if let Some(value) = json::decode(v0.as_str()) { return Ok(value); }\n",
                );
            }
            Some(JsonDirection::Encode) => {
                let borrow = if f.shared_params.contains(&0) {
                    ""
                } else {
                    "&"
                };
                writeln!(out, "if let Some(text) = json::encode({borrow}v0) {{ return Ok(Text::Owned(Rc::new(text))); }}").unwrap();
            }
            None => {}
        }
    }
}

fn map_decoder(id: usize, insert: usize, setter: &Function, out: &mut String) {
    let capacity = crate::ir::MAP_CAPACITY;
    let arg = |i, name: &str| {
        if setter.shared_params.contains(&i) {
            format!("&{name}")
        } else {
            name.to_owned()
        }
    };
    let key = arg(1, "key");
    let value = arg(2, "value");
    let call = if setter.direct_params.contains(&0) {
        format!("super::f{insert}(&mut map, {key}, {value});")
    } else {
        format!("map = super::f{insert}(map, {key}, {value}).1;")
    };
    // An overwrite leaves the dense key count unchanged. Replaying the
    // checked decoder then reports the original duplicate-key path.
    writeln!(
        out,
        r#"impl WireDecode for super::R{id} {{
        fn read(p: &mut Parser<'_>, depth: usize) -> Option<Self> {{
            p.take(b'{{').then_some(())?;
            let mut map = Self(
                Data::from(Vec::with_capacity({capacity})),
                Data::from(Vec::with_capacity({capacity})),
                Data::new({slots}, -1)
            );
            p.ws();
            if !p.take(b'}}') {{
                loop {{
                    let key = Text::read(p, depth)?;
                    p.separator(b':')?;
                    let value = p.typed(depth + 1)?;
                    let count = map.0.length();
                    {call}
                    if map.0.length() == count {{ return None; }}
                    p.ws();
                    if p.take(b'}}') {{ break; }}
                    p.take(b',').then_some(())?;
                    p.ws();
                }}
            }}
            Some(map)
        }}
    }}"#,
        slots = capacity * 2
    )
    .unwrap();
}

fn map_encoder(id: usize, out: &mut String) {
    writeln!(
        out,
        r#"impl WireEncode for super::R{id} {{
        const HINT: usize = 2;
        fn emit(&self, w: &mut Writer, depth: usize) -> Option<()> {{
            w.object(&self.0, &self.1, depth)
        }}
    }}"#
    )
    .unwrap();
}

// A present option shares the payload's wire value. Neither Some nor None
// adds a container level or spends another item from the document budget.
fn option_decoder(id: usize, out: &mut String) {
    writeln!(
        out,
        r#"impl WireDecode for super::R{id} {{
        fn read(p: &mut Parser<'_>, depth: usize) -> Option<Self> {{
            if p.literal("null") {{
                Some(Self(None, 1))
            }} else {{
                Some(Self(Some(WireDecode::read(p, depth)?), 0))
            }}
        }}
    }}"#
    )
    .unwrap();
}

fn option_encoder(id: usize, out: &mut String) {
    writeln!(
        out,
        r#"impl WireEncode for super::R{id} {{
        const HINT: usize = 4;
        fn emit(&self, w: &mut Writer, depth: usize) -> Option<()> {{
            match (&self.0, self.1) {{
                (Some(item), 0) => item.emit(w, depth),
                (None, 1) => w.literal("null"),
                _ => None,
            }}
        }}
    }}"#
    )
    .unwrap();
}

// Accept any order. Only absent keys can use defaults or implicit None.
// Extras, duplicates and invalid values replay the checked body.
fn decoder(id: usize, record: &Record, layout: &crate::ir::JsonLayout, out: &mut String) {
    let count = record.fields.len();
    writeln!(
        out,
        "impl WireDecode for super::R{id} {{
        fn read(p: &mut Parser<'_>, depth: usize) -> Option<Self> {{
        p.take(b'{{').then_some(())?;"
    )
    .unwrap();
    for i in 0..count {
        writeln!(out, "let mut f{i} = None;").unwrap();
    }
    if count != 0 {
        writeln!(out, "for n in 0..{count} {{").unwrap();
        if !layout.defaults.is_empty()
            || record
                .fields
                .iter()
                .any(|f| matches!(f.ty, Type::Choice(_)))
        {
            // Check for the closing brace before consuming the comma. A
            // comma followed by a brace must still be a syntax error.
            out.push_str("p.ws(); if p.peek() == Some(b'}') { break; }\n");
        }
        out.push_str("if n != 0 { p.separator(b',')?; }\np.ws();\nlet key = match n {\n");
        // Common ordered keys are fixed byte strings including both quotes.
        // The full string parser also recognizes escaped and reordered names.
        for (i, field) in record.fields.iter().enumerate() {
            let token = format!("\"{}\"", field.name);
            writeln!(out, "{i} if p.literal({token:?}) => {i},").unwrap();
        }
        out.push_str("_ => match p.string().ok()?.as_ref() {\n");
        for (i, field) in record.fields.iter().enumerate() {
            writeln!(out, "{:?} => {i},", field.name).unwrap();
        }
        out.push_str("_ => return None,\n} };\np.separator(b':')?; match key {\n");
        for i in 0..count {
            writeln!(
                out,
                "{i} if f{i}.is_none() => f{i} = Some(p.typed(depth + 1)?),"
            )
            .unwrap();
        }
        out.push_str("_ => return None,\n} }\n");
    }
    out.push_str("p.separator(b'}')?; Some(Self(");
    for (i, field) in record.fields.iter().enumerate() {
        if let Some(default) = layout.defaults.get(&i) {
            write!(out, "f{i}.unwrap_or_else(|| {}),", super::literal(default)).unwrap();
        } else if let Type::Choice(option) = field.ty {
            write!(out, "f{i}.unwrap_or(super::R{option}(None, 1)),").unwrap();
        } else {
            write!(out, "f{i}?,").unwrap();
        }
    }
    out.push_str("))\n}}\n");
}

fn encoder(id: usize, record: &Record, out: &mut String) {
    let hint = 2 + record
        .fields
        .iter()
        .map(|f| f.name.len() + 5)
        .sum::<usize>();
    writeln!(
        out,
        "impl WireEncode for super::R{id} {{
        const HINT: usize = {hint};
        fn emit(&self, w: &mut Writer, depth: usize) -> Option<()> {{"
    )
    .unwrap();
    if record.fields.is_empty() {
        out.push_str("w.literal(\"{\")?;\n");
    }
    for (i, field) in record.fields.iter().enumerate() {
        let prefix = if i == 0 { "{" } else { "," };
        let key = format!("{prefix}\"{}\":", field.name);
        writeln!(out, "w.literal({key:?})?; w.value(&self.{i}, depth + 1)?;").unwrap();
    }
    out.push_str("w.literal(\"}\")\n}}\n");
}
