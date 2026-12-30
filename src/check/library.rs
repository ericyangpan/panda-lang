//! Link ordinary Panda library bodies on demand. Internal names cannot be
//! spelled by application code. The normal checker specializes each call.
use super::*;
use std::borrow::Cow;

pub(super) fn operation(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()? {
        "append!" => Some("append!"),
        "append_all!" => Some("append_all!"),
        "replace!" => Some("replace!"),
        "pop!" => Some("pop!"),
        "truncate!" => Some("truncate!"),
        "clear!" => Some("clear!"),
        "remove!" => Some("remove!"),
        "insert!" => Some("insert!"),
        "swap!" => Some("swap!"),
        "reverse!" => Some("reverse!"),
        "reversed" => Some("reversed"),
        "sorted" | "merge" => Some("sorted"),
        "unique" | "key_set" => Some("unique"),
        "union" => Some("union"),
        "intersection" => Some("intersection"),
        "difference" => Some("difference"),
        "symmetric_difference" => Some("symmetric_difference"),
        "subset?" => Some("subset?"),
        "disjoint?" | "disjoint_keys?" => Some("disjoint?"),
        "frequencies" | "increment!" => Some("frequencies"),
        "get_or_insert!" => Some("get_or_insert!"),
        "merge!" => Some("merge!"),
        "set!" | "reindex!" | "insert_at!" | "insert_or_find!" => Some("set!"),
        "close_gap!" | "shift_indices!" => Some("remove!"),
        _ => None,
    }
}

pub(super) const ARRAY_SEARCH: &[&str] = &[
    "contains?",
    "index_of",
    "last_index_of",
    "count",
    "starts_with?",
    "ends_with?",
];

pub(super) fn array_search(f: &ast::Function) -> Option<&str> {
    f.name
        .text
        .strip_prefix("$std.array.")
        .filter(|name| ARRAY_SEARCH.contains(name))
}

fn map_type(ty: &ast::Type) -> Option<Span> {
    match ty {
        ast::Type::Applied(n, _) if n.text == "Map" => Some(n.span),
        ast::Type::Applied(_, args) => args.iter().find_map(map_type),
        ast::Type::Result(_, v, _) => map_type(v),
        _ => None,
    }
}

pub(super) fn link(module: &ast::Module) -> Result<Cow<'_, ast::Module>> {
    let mut arrays = BTreeMap::new();
    let mut math = BTreeMap::new();
    let mut maps = module
        .records
        .iter()
        .flat_map(|r| &r.fields)
        .find_map(|p| map_type(&p.ty))
        .or_else(|| module.domains.iter().find_map(|d| map_type(&d.base)))
        .or_else(|| {
            module
                .enums
                .iter()
                .flat_map(|e| e.payloads.iter().flatten())
                .find_map(|p| map_type(&p.ty))
        });
    for f in &module.functions {
        maps = maps
            .or_else(|| map_type(&f.result))
            .or_else(|| f.params.iter().find_map(|p| map_type(&p.ty)));
        for line in &f.body {
            line.visit(&mut |expr| match &expr.kind {
                ast::Kind::Call {
                    receiver,
                    name,
                    type_args,
                    ..
                } => {
                    if receiver.is_some()
                        && (ARRAY_SEARCH.contains(&name.text.as_str())
                            || matches!(
                                name.text.as_str(),
                                "append!"
                                    | "append_all!"
                                    | "pop!"
                                    | "truncate!"
                                    | "clear!"
                                    | "remove!"
                                    | "insert!"
                                    | "first"
                                    | "last"
                                    | "swap!"
                                    | "reverse!"
                                    | "reversed"
                                    | "replace!"
                            ))
                    {
                        arrays.entry(name.text.clone()).or_insert(expr.span);
                    }
                    if let Some(
                        op @ ("min" | "max" | "abs" | "sign" | "even?" | "odd?" | "gcd" | "lcm"
                        | "sum" | "product" | "minimum" | "maximum"),
                    ) = name.text.strip_prefix("std.math.")
                    {
                        math.entry(op.to_string()).or_insert(name.span);
                    }
                    if name.text == "Map" {
                        maps.get_or_insert(name.span);
                    }
                    maps = maps.or_else(|| type_args.iter().find_map(map_type));
                }
                ast::Kind::Assign {
                    annotation: Some(ty),
                    ..
                } => maps = maps.or_else(|| map_type(ty)),
                _ => {}
            });
        }
    }
    let mut result = Cow::Borrowed(module);
    if let Some(&at) = math.get("odd?") {
        math.entry("even?".into()).or_insert(at);
    }
    if let Some(&at) = math.get("lcm") {
        math.entry("gcd".into()).or_insert(at);
    }
    if let Some(&at) = math.get("gcd") {
        math.entry("abs".into()).or_insert(at);
    }
    if let Some(&at) = math.values().next() {
        let sdk =
            crate::parser::parse_mapped(include_str!("../../sdk/std/math.pnd"), false, |_| at)?;
        for mut f in sdk.module.functions {
            if math.contains_key(&f.name.text) {
                f.name.text = format!("std.math.{}", f.name.text);
                result.to_mut().functions.push(f);
            }
        }
    }
    if let Some(at) = maps {
        for name in ["append!", "remove!"] {
            arrays.entry(name.into()).or_insert(at);
        }
        let sdk =
            crate::parser::parse_mapped(include_str!("../../sdk/std/map.pnd"), false, |_| at)?;
        for mut f in sdk.module.functions {
            f.name.text = format!("$std.map.{}", method(&f));
            result.to_mut().functions.push(f);
        }
    }
    if let Some(&at) = arrays.get("reverse!") {
        arrays.entry("swap!".into()).or_insert(at);
    }
    if let Some(&at) = arrays.get("pop!") {
        arrays.entry("last".into()).or_insert(at);
    }
    if let Some(&at) = arrays.get("append_all!").or_else(|| arrays.get("insert!")) {
        arrays.entry("append!".into()).or_insert(at);
    }
    if let Some(&at) = arrays.values().next() {
        let source = include_str!("../../sdk/std/array.pnd");
        let sdk = crate::parser::parse_mapped(source, false, |_| at)?;
        for mut f in sdk.module.functions {
            let name = method(&f);
            if arrays.contains_key(&name) {
                f.name.text = format!("$std.array.{name}");
                result.to_mut().functions.push(f);
            }
        }
    }
    Ok(result)
}

fn method(f: &ast::Function) -> String {
    let suffix = if f.params[0].access == Access::Mut {
        "!"
    } else {
        ""
    };
    format!("{}{suffix}", f.name.text)
}

const ORDERED: &str = "std.collections.Ordered";
pub(super) fn bundled(f: &ast::Function) -> bool {
    f.name.text.starts_with("$std.")
        || f.name.text.starts_with("std.math.")
        || f.name.text.starts_with("std.collections.")
        || f.implementation.as_ref().is_some_and(|i| i.text == ORDERED)
            && f.owner
                .as_ref()
                .is_some_and(|o| matches!(o.text.as_str(), "Int" | "Decimal" | "String"))
}

pub(super) fn intrinsic(key: &str) -> Option<&'static str> {
    match key {
        "even?" => Some("std.math.even?"),
        "gcd" => Some("std.math.gcd"),
        "abs" => Some("std.math.abs"),
        "advance" => Some("$std.collections.advance"),
        "at" => Some("$std.collections.at"),
        "ordered?" => Some("$std.collections.ordered?"),
        "merge" => Some("$std.collections.merge"),
        "unique" => Some("std.collections.unique"),
        "key_set" => Some("$std.collections.key_set"),
        "disjoint_keys?" => Some("$std.collections.disjoint_keys?"),
        "compare_text" => Some("std.text.compare"),
        _ => codec::intrinsic(key),
    }
}

/// Link the interface before resolving any explicit application implementations.
pub(crate) fn collections_sdk(module: &mut ast::Module, at: Option<Span>) -> Result<()> {
    let Some(at) = at else { return Ok(()) };
    let mut sdk =
        crate::parser::parse_mapped(include_str!("../../sdk/std/collections.pnd"), false, |_| at)?
            .module;
    module.generated_from.get_or_insert(module.functions.len());
    for i in &mut sdk.interfaces {
        i.name.text = ORDERED.into();
    }
    for f in &mut sdk.functions {
        if let Some(owner) = &mut f.owner {
            owner.text = ORDERED.into();
        } else if f.name.text.ends_with("_before?") {
            let primitive = match f.params[0].ty {
                ast::Type::Int => "Int",
                ast::Type::Decimal => "Decimal",
                ast::Type::Text => "String",
                _ => unreachable!(),
            };
            let owner = Name {
                text: primitive.into(),
                span: at,
            };
            let interface = Name {
                text: ORDERED.into(),
                span: at,
            };
            sdk.implementations.push(ast::Implementation {
                derive: None,
                associated: vec![],
                type_level: true,
                owner: owner.clone(),
                interface: interface.clone(),
            });
            f.name.text = "before?".into();
            f.owner = Some(owner);
            f.implementation = Some(interface);
        } else {
            let prefix = if matches!(
                f.name.text.as_str(),
                "at" | "advance" | "ordered?" | "merge" | "key_set" | "disjoint_keys?"
            ) {
                "$std.collections"
            } else {
                "std.collections"
            };
            f.name.text = format!("{prefix}.{}", f.name.text);
        }
        for bound in f.bounds.values_mut() {
            bound.text = ORDERED.into();
        }
    }
    module.interfaces.extend(sdk.interfaces);
    module.implementations.extend(sdk.implementations);
    module.functions.extend(sdk.functions);
    Ok(())
}
