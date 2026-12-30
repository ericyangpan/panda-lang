//! Link ordinary Panda library bodies on demand. Internal names cannot be
//! spelled by application code. The normal checker specializes each call.
use super::*;
use std::borrow::Cow;

pub(super) fn operation(name: &str) -> Option<&'static str> {
    match name.rsplit('.').next()? {
        "append!" => Some("append!"),
        "append_all!" => Some("append_all!"),
        "replace!" => Some("replace!"),
        "reversed" => Some("reversed"),
        "set!" | "reindex!" => Some("set!"),
        _ => None,
    }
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
                        && matches!(
                            name.text.as_str(),
                            "append!" | "append_all!" | "first" | "last" | "reversed" | "replace!"
                        )
                    {
                        arrays.entry(name.text.clone()).or_insert(expr.span);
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
    if let Some(at) = maps {
        for name in ["append!", "append_all!", "replace!"] {
            arrays.entry(name.into()).or_insert(at);
        }
        let sdk =
            crate::parser::parse_mapped(include_str!("../../sdk/std/map.pnd"), false, |_| at)?;
        for mut f in sdk.module.functions {
            f.name.text = format!("$std.map.{}", method(&f));
            result.to_mut().functions.push(f);
        }
    }
    if let Some(&at) = arrays.get("append_all!").or_else(|| arrays.get("reversed")) {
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
