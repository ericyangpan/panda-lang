//! Expand the two official JSON implementations into ordinary Panda AST.
//! Only syntax and the already resolved layout inform generation. The normal
//! checker verifies calls, field order, validation, effects and failure paths.
use crate::{
    Code, Span,
    ast::{
        self, Access, Assignment, Expr, Function, Kind, Name, Parameter, Pattern, Type as A,
        Visibility,
    },
    check::interfaces::{argument, assign, call, expression as expr, load},
    diagnostic::Result,
    ir::Type,
    records::{OPTION, Types},
};
pub(crate) const ENCODABLE: &str = "std.json.Encodable";
pub(crate) const DECODABLE: &str = "std.json.Decodable";
const DECODE: &str = "std.json.DecodeError";
const ENCODE: &str = "std.json.EncodeError";

fn name(span: Span, text: impl Into<String>) -> Name {
    Name {
        text: text.into(),
        span,
    }
}
fn text(at: Span, value: impl Into<String>) -> Expr {
    expr(at, Kind::Text(value.into()))
}
fn invoke(at: Span, key: &str, args: Vec<Expr>) -> Expr {
    call(
        at,
        key.to_owned(),
        args.into_iter()
            .map(|v| argument(v, None, Access::Value))
            .collect(),
        false,
    )
}
fn attempt(value: Expr) -> Expr {
    expr(value.span, Kind::Try(Box::new(value)))
}
fn param(at: Span, n: &str, ty: A) -> Parameter {
    Parameter {
        name: name(at, n),
        label: (n == "$text").then(|| name(at, "text")),
        label_required: false,
        default: None,
        access: Access::Value,
        ty,
    }
}

fn method(at: Span, encode: bool, owner: Name, implementation: Option<Name>) -> Function {
    let parameter = if encode {
        param(at, "@", A::Named(owner.clone()))
    } else {
        param(at, "$text", A::Text)
    };
    Function {
        binding: None,
        owner_parameters: 0,
        name: name(at, if encode { "encode" } else { "decode" }),
        generics: vec![],
        bounds: Default::default(),
        owner: Some(owner),
        implementation,
        params: vec![parameter],
        result: if encode {
            A::Text
        } else {
            A::Named(name(at, "Self"))
        },
        result_span: Some(at),
        fails: vec![name(at, if encode { ENCODE } else { DECODE })],
        effects: vec![],
        forbids: vec![],
        body: vec![],
    }
}

/// Install nominal requirements and constrained generic entry points only
/// when the standard module is imported. Both manual and derived methods
/// pass through the same validation of their wire input or output.
fn standard(module: &mut ast::Module, anchor: Span, encode: bool) {
    // Distinct, valid source locations for the two generated dispatch sites.
    let start = anchor.start + usize::from(!encode);
    let at = Span {
        start,
        end: start + 1,
    };
    let view = name(at, if encode { ENCODABLE } else { DECODABLE });
    module.interfaces.push(ast::Interface {
        name: view.clone(),
        within: vec![],
        associated: vec![],
        type_level: !encode,
    });
    let requirement = method(at, encode, view.clone(), None);
    let mut wrapper = requirement.clone();
    module.functions.push(requirement);
    let ty = name(at, "$T");
    let arg = name(at, "$input");
    wrapper.name = name(
        at,
        if encode {
            "std.json.encode"
        } else {
            "std.json.decode"
        },
    );
    wrapper.owner = None;
    wrapper.params = vec![param(
        at,
        &arg.text,
        if encode {
            A::Named(ty.clone())
        } else {
            A::Text
        },
    )];
    wrapper.params[0].label = Some(name(at, if encode { "value" } else { "text" }));
    let mut dispatch = if encode {
        invoke(at, "encode", vec![])
    } else {
        // Expose the same strict wire check without constructing a Panda value.
        let checked = attempt(invoke(anchor, "$json.Validate", vec![load(&arg)]));
        module.functions.push(Function {
            name: name(at, "std.json.validate"),
            result: A::Unit,
            result_span: None,
            body: vec![expr(at, Kind::Discard(Box::new(checked.clone())))],
            ..wrapper.clone()
        });
        wrapper.result = A::Named(ty.clone());
        invoke(at, "decode", vec![checked])
    };
    wrapper.bounds.insert(ty.text.clone(), view);
    wrapper.generics = vec![ty.clone()];
    if let Kind::Call { receiver, .. } = &mut dispatch.kind {
        *receiver = Some(Box::new(load(if encode { &arg } else { &ty })));
    }
    let result = attempt(dispatch);
    wrapper.body.push(if encode {
        attempt(invoke(anchor, "$json.CheckEncoding", vec![result]))
    } else {
        result
    });
    module.functions.push(wrapper);
}

/// Primitive codecs are ordinary explicit implementations supplied by the
/// standard module. Generic callers resolve them through the same bounds.
pub(crate) const BUILTIN_CODECS: &[(&str, Type)] = &[
    ("Int", Type::Int),
    ("Float", Type::Float),
    ("Decimal", Type::Decimal),
    ("Bool", Type::Bool),
    ("String", Type::Text),
    ("Array[Int]", Type::ArrayInt),
    ("Array[String]", Type::ArrayText),
];

fn builtin_codec(module: &mut ast::Module, at: Span, ty: &str, encode: bool) {
    let view = name(at, if encode { ENCODABLE } else { DECODABLE });
    let owner = name(at, ty);
    let mut f = method(at, encode, owner.clone(), Some(view.clone()));
    let op = if encode { "Encode" } else { "Decode" };
    let ty = match ty {
        "Array[Int]" => "IntArray",
        "Array[String]" => "TextArray",
        _ => ty,
    };
    let arg = load(&f.params[0].name);
    f.body
        .push(attempt(invoke(at, &format!("$json.{op}{ty}"), vec![arg])));
    module.implementations.push(ast::Implementation {
        derive: None,
        associated: vec![],
        type_level: !encode,
        owner,
        interface: view,
    });
    module.functions.push(f);
}

/// Resolve source aliases against these same declarations before deriving bodies.
pub(crate) fn declare(module: &mut ast::Module, anchor: Span) {
    module.generated_from.get_or_insert(module.functions.len());
    standard(module, anchor, true);
    standard(module, anchor, false);
}

pub(crate) fn prepare(module: &mut ast::Module, anchor: Option<Span>) -> Result<()> {
    for i in &module.implementations {
        if let Some(at) = i.derive
            && !matches!(i.interface.text.as_str(), ENCODABLE | DECODABLE)
        {
            return Err(at
                .issue(Code::TYPE, "derive requires an official JSON interface")
                .note(i.interface.span, "unsupported interface"));
        }
        if let Some(at) = i.derive
            && let Some(record) = module.records.iter().find(|r| r.name.text == i.owner.text)
        {
            if !record.generics.is_empty() {
                return Err(at.issue(Code::TYPE, "derive requires a concrete record declaration"));
            }
            let encode = i.interface.text == ENCODABLE;
            if !encode && record.init != Visibility::Public {
                return Err(at
                    .issue(Code::PRIVATE, "derived JSON decoding requires pub init")
                    .note(record.name.span, "constructor is not public"));
            }
            for field in &record.fields {
                if field.visibility != Visibility::Public {
                    return Err(at
                        .issue(
                            Code::PRIVATE,
                            format!(
                                "JSON derivation requires public field '{}'",
                                field.name.text
                            ),
                        )
                        .note(field.name.span, "non-public field"));
                }
            }
        }
    }
    let Some(anchor) = anchor else { return Ok(()) };
    for &(ty, _) in BUILTIN_CODECS {
        builtin_codec(module, anchor, ty, true);
        builtin_codec(module, anchor, ty, false);
    }
    let sdk = crate::parser::parse_sdk(include_str!("../sdk/std/json.panda"), anchor)?;
    for mut f in sdk.functions {
        f.name.text = format!("$std.json.{}", f.name.text);
        for n in f.bounds.values_mut().chain(&mut f.fails) {
            n.text = format!("std.json.{}", n.text);
        }
        module.functions.push(f);
    }
    if module.implementations.iter().all(|i| i.derive.is_none()) {
        return Ok(());
    }
    module.deep = true;
    let generated = crate::stack::run(true, || {
        let types = Types::collect(module)?;
        let mut generated = vec![];
        for i in &module.implementations {
            let Some(at) = i.derive else { continue };
            types.check_method_owner(&i.owner).map_err(|error| {
                error.note(at, "JSON derivation requires a concrete record declaration")
            })?;
            let Some(Type::Record(id)) = types.named(&i.owner.text) else {
                return Err(at
                    .issue(Code::TYPE, "JSON derivation requires a record")
                    .note(i.owner.span, "target type"));
            };
            // Specialized layouts can have IDs beyond the source declarations.
            let Some(record) = module.records.get(id) else {
                return Err(at
                    .issue(Code::TYPE, "derive requires a concrete record declaration")
                    .note(i.owner.span, "target type"));
            };
            let encode = i.interface.text == ENCODABLE;
            let mut f = method(at, encode, i.owner.clone(), Some(i.interface.clone()));
            let builder = Builder {
                at,
                types: &types,
                encode,
            };
            f.body = builder.body(id, record)?;
            generated.push(f);
        }
        Ok(generated)
    })?;
    module.functions.extend(generated);
    Ok(())
}

struct Builder<'a, 'm> {
    at: Span,
    types: &'a Types<'m>,
    encode: bool,
}

fn branch(at: Span, case: &str, binding: Option<&str>, value: Expr) -> (Pattern, ast::Block) {
    let fields = binding
        .map(|n| {
            (
                None,
                Pattern {
                    name: name(at, n),
                    fields: vec![],
                },
            )
        })
        .into_iter()
        .collect();
    (
        Pattern {
            name: name(at, case),
            fields,
        },
        vec![value],
    )
}

fn choose(a: Expr, b: &str, yes: Expr, no: Expr) -> Expr {
    let at = a.span;
    let condition = expr(
        at,
        Kind::Binary {
            op: ast::Op::Equal,
            left: Box::new(a),
            right: Box::new(text(at, b)),
        },
    );
    expr(
        at,
        Kind::If {
            condition: Box::new(condition),
            then: vec![yes],
            otherwise: vec![no],
        },
    )
}

fn join(at: Span, mut pieces: Vec<Expr>) -> Expr {
    if pieces.len() == 1 {
        return pieces.pop().unwrap();
    }
    let right = pieces.split_off(pieces.len() / 2);
    attempt(invoke(
        at,
        "$json.Concat",
        vec![join(at, pieces), join(at, right)],
    ))
}

impl Builder<'_, '_> {
    fn optional(&self, ty: Type) -> Option<Type> {
        let Type::Choice(id) = ty else { return None };
        let info = &self.types.choices[&id];
        (info.template == OPTION).then(|| info.args[0])
    }

    fn body(&self, id: usize, record: &ast::Record) -> Result<ast::Block> {
        let at = self.at;
        let mut body = vec![];
        let input = || load(&name(at, "$text"));
        if !self.encode {
            let keys = record
                .fields
                .iter()
                .map(|f| f.name.text.as_str())
                .collect::<Vec<_>>()
                .join("|");
            body.push(attempt(invoke(
                at,
                "$json.Shape",
                vec![input(), text(at, keys)],
            )));
        }
        let mut args = vec![];
        let mut pieces = vec![];
        for (i, field) in record.fields.iter().enumerate() {
            let ty = self.types.records[id].fields[i].ty;
            let key = &field.name;
            if self.encode {
                let prefix = if i == 0 { "{" } else { "," };
                pieces.push(text(at, format!("{prefix}\"{}\":", key.text)));
                let value = expr(
                    at,
                    Kind::Field(Box::new(load(&name(at, "@"))), field.name.clone()),
                );
                pieces.push(self.convert(ty, key, value)?);
            } else {
                let raw = name(at, format!("$token{i}"));
                let value = attempt(invoke(
                    at,
                    "$json.Field",
                    vec![input(), text(at, &key.text)],
                ));
                body.push(assign(&raw, Assignment::Immutable, value));
                let mut decoded = self.convert(ty, key, load(&raw))?;
                if let Some(default) = self.types.defaults.get(&(id, i)) {
                    decoded = choose(load(&raw), "", default.syntax(at), decoded);
                } else if self.optional(ty).is_some() {
                    decoded = choose(load(&raw), "", load(&name(at, "None")), decoded);
                }
                args.push(argument(decoded, Some(field.name.clone()), Access::Value));
            }
        }
        if self.encode {
            pieces.push(text(at, if pieces.is_empty() { "{}" } else { "}" }));
            body.push(join(at, pieces));
        } else {
            body.push(call(at, record.name.text.clone(), args, false));
        }
        Ok(body)
    }

    /// Each failing child produces its own prefixed error value. The same
    /// error path survives assignment, pattern binding and re-propagation.
    fn checked(&self, value: Expr, key: &Name, validation: bool) -> Expr {
        let at = self.at;
        let error = if validation { DECODE } else { "$error" };
        let op = if self.encode {
            "$json.EncodePrefix"
        } else {
            "$json.DecodePrefix"
        };
        let prefixed = invoke(at, op, vec![load(&name(at, error)), text(at, &key.text)]);
        expr(
            at,
            Kind::Switch {
                value: Box::new(value),
                arms: vec![
                    branch(at, "Ok", Some("$ok"), load(&name(at, "$ok"))),
                    branch(
                        at,
                        "Err",
                        Some(if validation { "_" } else { "$error" }),
                        expr(at, Kind::Fail(Box::new(prefixed))),
                    ),
                ],
            },
        )
    }

    fn syntax(&self, ty: Type) -> A {
        match crate::check::codec::container(self.types, ty) {
            Some(("array", item)) => A::Applied(name(self.at, "Array"), vec![self.syntax(item)]),
            Some(("map", item)) => {
                A::Applied(name(self.at, "Map"), vec![A::Text, self.syntax(item)])
            }
            Some(("option", item)) => A::Applied(name(self.at, "Option"), vec![self.syntax(item)]),
            _ => A::Named(name(self.at, self.types.label(ty))),
        }
    }

    fn convert(&self, ty: Type, key: &Name, value: Expr) -> Result<Expr> {
        let at = self.at;
        let missing = || {
            let interface = if self.encode { ENCODABLE } else { DECODABLE };
            at.issue(
                Code::TYPE,
                format!(
                    "field '{}' requires {interface} for '{}'",
                    key.text,
                    self.types.label(ty)
                ),
            )
            .note(key.span, "unsupported field declared here")
        };
        if let Some(inner) = self.optional(ty) {
            // A second optional layer could not be distinguished from null.
            if self.optional(inner).is_some() {
                return Err(missing());
            }
            return Ok(if self.encode {
                let some = self.convert(inner, key, load(&name(at, "$present")))?;
                expr(
                    at,
                    Kind::Switch {
                        value: Box::new(value),
                        arms: vec![
                            branch(at, "Some", Some("$present"), some),
                            branch(at, "None", None, text(at, "null")),
                        ],
                    },
                )
            } else {
                let some = invoke(at, "Some", vec![self.convert(inner, key, value.clone())?]);
                choose(value, "null", load(&name(at, "None")), some)
            });
        }
        // A user-defined codec owns the wire format in its direction, even
        // when the field stores a nominal scalar or a transparent alias of it.
        // Use the ordinary wrappers for validation and error path handling.
        let declared = || {
            let owner = self.types.label(ty);
            let interface = if self.encode { ENCODABLE } else { DECODABLE };
            self.types
                .source
                .implementations
                .iter()
                .any(|i| i.owner.text == owner && i.interface.text == interface)
        };
        if crate::check::codec::container(self.types, ty).is_some()
            || (matches!(ty, Type::Record(_) | Type::Domain { .. }) && declared())
        {
            let function = if self.encode {
                "std.json.encode"
            } else {
                "std.json.decode"
            };
            let mut nested = invoke(at, function, vec![value]);
            if !self.encode
                && let Kind::Call { type_args, .. } = &mut nested.kind
            {
                type_args.push(self.syntax(ty));
            }
            return Ok(self.checked(nested, key, false));
        }
        let domain = self.types.domain(ty);
        let base = domain.map_or(ty, |d| d.base);
        let operation = match base {
            Type::Int => "Int",
            Type::Bool => "Bool",
            Type::Decimal => "Decimal",
            Type::Float => "Float",
            Type::Text => "String",
            Type::ArrayInt => "IntArray",
            Type::ArrayText => "TextArray",
            _ => return Err(missing()),
        };
        let method = if self.encode { "Encode" } else { "Decode" };
        let mut target = format!("$json.{method}{operation}");
        if let Some(d) = domain
            && self.encode
        {
            target.push_str(&format!(":{}", d.name));
        }
        let decoded = self.checked(invoke(at, &target, vec![value]), key, false);
        if !self.encode
            && let Some(d) = domain
        {
            if self.types.named(&d.name) != Some(ty) {
                return Err(missing());
            }
            let converted = invoke(at, &d.name, vec![decoded]);
            return Ok(if d.invalid.is_some() {
                self.checked(converted, key, true)
            } else {
                converted
            });
        }
        Ok(decoded)
    }
}
