//! A declarative description is not executable. Only the exact reviewed
//! bridge built into this compiler may service the two native operations.
use super::Interface;
use crate::{
    Span,
    ast::{self, Name, Type, Visibility},
    ir::Binding,
    parser::Unit,
};
use serde_json::{Value, json};

pub(super) fn verify(view: &Interface, body: &str) -> Result<(), &'static str> {
    if view.package != "zlib"
        || view.version != "1.0.0"
        || view.abi != "c-zlib-1"
        || view.compiler != "panda-sdk-1"
    {
        return Err("untrusted native binding identity, version or ABI");
    }
    let plan: Value = serde_json::from_str(body).map_err(|_| "invalid native binding plan")?;
    if plan["input"]["lifetime"] != "call" || plan["input"]["retained"] != false {
        return Err("missing call-lifetime and no-retention evidence for the input view");
    }
    if plan["output"]["owner"] != "caller"
        || plan["output"]["storage"] != "private"
        || plan["output"]["commit"] != "success"
    {
        return Err("invalid output ownership or failure isolation");
    }
    if plan["forbids"] != json!([]) {
        return Err("zlib cannot promise a no-allocation contract");
    }
    if plan["effects"] != json!([]) {
        return Err("unverified native effects");
    }
    // This digest is part of the trusted compiler, never taken from the
    // candidate interface. The plan cannot select another symbol or library.
    const REVIEWED: &str = "4b1345577b544ea8bb039f814f48a50014924d0fcfd74396882057339cfb2e50";
    if super::digest(body) != REVIEWED {
        return Err("untrusted native binding plan or symbol");
    }
    Ok(())
}

pub(super) fn unit(
    span: impl Fn(&str) -> crate::diagnostic::Result<Span>,
) -> crate::diagnostic::Result<Unit> {
    let at = span("CompressionError")?;
    let name = |s: &str, span| Name {
        text: s.into(),
        span,
    };
    let mut module = ast::Module::default();
    module.access.insert(at.start, Visibility::Public);
    let variants = crate::ir::ZLIB_ERRORS;
    module.enums.push(ast::Enum {
        name: name("CompressionError", at),
        generics: vec![],
        payloads: vec![vec![]; variants.len()],
        variants: variants.iter().map(|s| name(s, at)).collect(),
    });
    for (binding, label) in [
        (Binding::Compress, "level"),
        (Binding::Decompress, "capacity"),
    ] {
        let at = span(binding.name())?;
        module.access.insert(at.start, Visibility::Public);
        module.functions.push(ast::Function {
            binding: Some(binding),
            owner_parameters: 0,
            generics: vec![],
            bounds: Default::default(),
            owner: None,
            implementation: None,
            name: name(binding.name(), at),
            params: vec![
                ast::Parameter {
                    name: name("data", at),
                    label: Some(name("data", at)),
                    label_required: false,
                    default: None,
                    access: ast::Access::Value,
                    ty: Type::ViewByte,
                },
                ast::Parameter {
                    name: name(label, at),
                    label: Some(name(label, at)),
                    label_required: true,
                    default: None,
                    access: ast::Access::Value,
                    ty: Type::Int,
                },
            ],
            result: Type::BufferByte,
            result_span: Some(at),
            fails: vec![name("CompressionError", at)],
            effects: vec![],
            forbids: vec![],
            body: vec![],
        });
    }
    Ok(Unit {
        module,
        imports: vec![],
    })
}
