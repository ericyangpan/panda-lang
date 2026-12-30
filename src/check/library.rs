//! Link ordinary Panda library bodies on demand. Internal names cannot be
//! spelled by application code. The normal checker specializes each call.
use super::*;
use std::borrow::Cow;

pub(super) fn operation(name: &str) -> Option<&'static str> {
    ["append!", "append_all!", "replace!", "reversed"]
        .into_iter()
        .find(|&op| name.rsplit('.').next() == Some(op))
}

pub(super) fn link(module: &ast::Module) -> Result<Cow<'_, ast::Module>> {
    let mut arrays = BTreeMap::new();
    for f in &module.functions {
        for line in &f.body {
            line.visit(&mut |expr| {
                if let ast::Kind::Call {
                    receiver: Some(_),
                    name,
                    ..
                } = &expr.kind
                    && matches!(
                        name.text.as_str(),
                        "append!" | "append_all!" | "first" | "last" | "reversed" | "replace!"
                    )
                {
                    arrays.entry(name.text.clone()).or_insert(expr.span);
                }
            });
        }
    }
    let mut result = Cow::Borrowed(module);
    if let Some(&at) = arrays.get("append_all!").or_else(|| arrays.get("reversed")) {
        arrays.entry("append!".to_owned()).or_insert(at);
    }
    if !arrays.is_empty() {
        let source = include_str!("../../sdk/std/array.pnd");
        let sdk = crate::parser::parse_at(source, 0, false)?;
        for f in sdk.module.functions {
            let suffix = if f.params[0].access == Access::Mut {
                "!"
            } else {
                ""
            };
            let method = format!("{}{suffix}", f.name.text);
            let Some(&at) = arrays.get(method.as_str()) else {
                continue;
            };
            let mut body = crate::parser::parse_mapped(source, false, |_| at)?
                .module
                .functions
                .into_iter()
                .find(|candidate| candidate.name.text == f.name.text)
                .unwrap();
            body.name.text = format!("$std.array.{method}");
            result.to_mut().functions.push(body);
        }
    }
    Ok(result)
}
