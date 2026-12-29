//! Relocate portable operations to declarations in the importing program.
//! The normal checker proves labels, access, types, effects and drop rules.
//! Re-encoding the isolated library must then recover every typed instruction.
use super::{Bundle, Source, Span, pil::*};
use crate::{
    Code as ErrorCode, Diagnostic,
    ast::{self as a, Kind as K, Name, Visibility},
    diagnostic::Result,
    parser::Unit,
};
use std::collections::BTreeMap;

fn invalid(at: Span) -> Diagnostic {
    at.issue(
        ErrorCode::TYPE,
        "invalid portable PIL declaration or operand",
    )
}

fn name(text: impl Into<String>, span: Span) -> Name {
    Name {
        text: text.into(),
        span,
    }
}
fn visible(public: bool) -> Visibility {
    if public {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

fn word(s: &str, method: bool) -> bool {
    let stem = if method {
        s.strip_suffix(['?', '!']).unwrap_or(s)
    } else {
        s
    };
    let mut chars = stem.chars();
    !crate::parser::reserved(s)
        && chars
            .next()
            .is_some_and(|c| c == '_' || unicode_ident::is_xid_start(c))
        && chars.all(unicode_ident::is_xid_continue)
        && crate::identifier::ignorable(s).is_none()
        && crate::nfc(s) == s
}

fn field_name(f: &Field, i: usize) -> String {
    f.name.clone().unwrap_or_else(|| format!("$field{i}"))
}
fn fn_name(f: &Function, i: usize) -> String {
    f.name.clone().unwrap_or_else(|| {
        let suffix = if f.receiver && f.params.first().is_some_and(|p| p.writable) {
            "!"
        } else {
            ""
        };
        format!("$fn{i}{suffix}")
    })
}
fn local(receiver: bool, i: usize) -> String {
    if receiver && i == 0 {
        "@".into()
    } else {
        format!("$p{i}")
    }
}

impl Literal {
    fn kind(&self, at: Span) -> Result<K> {
        Ok(match self {
            Self::Bool(x) => K::Bool(*x),
            Self::Int(x) => K::Int(*x),
            Self::Float(x) if f64::from_bits(*x).is_finite() => K::Float(*x),
            Self::Float(_) => return Err(invalid(at)),
            Self::String(s) => K::Text(s.clone()),
            Self::Unit => K::Unit,
        })
    }
}

impl Bundle {
    pub(in crate::project) fn unit(&self, file: &Source) -> Result<Unit> {
        crate::stack::run(true, || self.link_unit(file))
    }

    fn link_unit(&self, file: &Source) -> Result<Unit> {
        let mut module = a::Module {
            deep: true,
            ..Default::default()
        };
        let origin = Span {
            start: file.base,
            end: file.base,
        };
        let public_span = |member: &str| -> Result<Span> {
            let key = format!("{}.{}", file.module_id(), member);
            let span = self.locations.get(&key).ok_or_else(|| invalid(origin))?;
            Ok(Span {
                start: file.base + span.start,
                end: file.base + span.end,
            })
        };
        let super::Payload::Portable(object) = &self.object else {
            return super::sdk::unit(public_span);
        };
        let code = &object.code;
        let mut cx = Relocate {
            code,
            module: &file.module,
            span: origin,
            receiver: false,
            slots: 0,
        };
        for (index, r) in code
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.module == file.module)
        {
            if r.name.as_ref().is_some_and(|n| !word(n, false)) || r.fields.is_empty() {
                return Err(invalid(origin));
            }
            cx.span = r
                .name
                .as_deref()
                .map(public_span)
                .transpose()?
                .unwrap_or(origin);
            let at = cx.span;
            let fields = r
                .fields
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    if field.name.as_ref().is_some_and(|n| !word(n, false)) {
                        return Err(invalid(at));
                    }
                    let default = field
                        .default
                        .as_ref()
                        .map(|v| v.kind(at).map(|kind| a::Expr { kind, span: at }))
                        .transpose()?;
                    Ok(a::Field {
                        name: name(field_name(field, i), at),
                        ty: cx.ty(field.ty)?,
                        visibility: visible(field.name.is_some()),
                        mutable: field.writable,
                        default,
                    })
                })
                .collect::<Result<_>>()?;
            module.access.insert(at.start, visible(r.name.is_some()));
            for (enabled, codec, level) in [
                (r.encode, "Encodable", false),
                (r.decode, "Decodable", true),
            ] {
                if !enabled {
                    continue;
                }
                let local = cx.record_name(index)?;
                let site = if r.name.is_some() {
                    public_span(&format!("{local} as std.json.{codec}"))?
                } else {
                    origin
                };
                module.implementations.push(a::Implementation {
                    owner: name(local, at),
                    interface: name(format!("json.{codec}"), site),
                    type_level: level,
                    associated: vec![],
                    derive: Some(Span {
                        start: site.end,
                        end: site.end,
                    }),
                });
            }
            module.records.push(a::Record {
                name: name(cx.record_name(index)?, at),
                init: visible(r.construct),
                fields,
            });
        }
        for (index, f) in code
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.module == file.module)
        {
            if f.name
                .as_ref()
                .is_some_and(|s| !word(s, true) || s == "main" || s.starts_with("test_"))
                || f.body.is_empty()
                || f.fails.iter().any(|s| !crate::records::builtin_error(s))
                || f.effects.iter().any(|s| s != "Console")
                || f.receiver
                    && (f.owner.is_none()
                        || f.params
                            .first()
                            .is_none_or(|p| Some(p.ty) != f.owner.map(Type::Record)))
            {
                return Err(invalid(origin));
            }
            let owner = f.owner.map(|i| cx.record_name(i)).transpose()?;
            let key = fn_name(f, index);
            let writable = f.receiver && f.params.first().is_some_and(|p| p.writable);
            if key.ends_with('!') != writable
                || (key.ends_with('?') && f.result != Type::Bool)
                || (f.receiver && f.params[0].label.is_some())
            {
                return Err(invalid(origin));
            }
            let qualified = owner
                .as_ref()
                .map_or_else(|| key.clone(), |o| format!("{o}.{key}"));
            let at = if f.name.is_some() {
                public_span(&qualified)?
            } else {
                origin
            };
            cx.span = at;
            cx.receiver = f.receiver;
            cx.slots = f.params.len();
            let params = f
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if p.label.as_ref().is_some_and(|s| !word(s, false)) {
                        return Err(invalid(at));
                    }
                    Ok(a::Parameter {
                        name: name(local(f.receiver, i), at),
                        label: p.label.as_ref().map(|n| name(n, at)),
                        access: if p.writable {
                            a::Access::Mut
                        } else {
                            a::Access::Value
                        },
                        ty: cx.ty(p.ty)?,
                    })
                })
                .collect::<Result<_>>()?;
            module.access.insert(at.start, visible(f.name.is_some()));
            module.functions.push(a::Function {
                binding: None,
                generics: vec![],
                bounds: BTreeMap::new(),
                owner: owner.map(|s| name(s, at)),
                implementation: None,
                name: name(key, at),
                params,
                result: cx.ty(f.result)?,
                result_span: Some(at),
                fails: f.fails.iter().map(|n| name(n, at)).collect(),
                effects: f.effects.iter().map(|n| name(n, at)).collect(),
                forbids: f
                    .no_alloc
                    .then(|| name("HeapAlloc", at))
                    .into_iter()
                    .collect(),
                body: cx.block(&f.body)?,
            });
        }
        let imports = if module.implementations.is_empty() {
            vec![]
        } else {
            vec![vec![name("std", origin), name("json", origin)]]
        };
        Ok(Unit { module, imports })
    }
}

struct Relocate<'a> {
    code: &'a Code,
    module: &'a str,
    span: Span,
    receiver: bool,
    slots: usize,
}
impl Relocate<'_> {
    fn record(&self, i: usize) -> Result<&Record> {
        self.code
            .records
            .get(i)
            .filter(|r| r.module == self.module)
            .ok_or_else(|| invalid(self.span))
    }
    fn record_name(&self, i: usize) -> Result<String> {
        Ok(self
            .record(i)?
            .name
            .clone()
            .unwrap_or_else(|| format!("$record{i}")))
    }
    fn ty(&self, t: Type) -> Result<a::Type> {
        Ok(match t {
            Type::Int => a::Type::Int,
            Type::Unit => a::Type::Unit,
            Type::Float => a::Type::Float,
            Type::String => a::Type::Text,
            Type::Bool => a::Type::Bool,
            Type::Record(i) => a::Type::Named(name(self.record_name(i)?, self.span)),
        })
    }
    fn block(&mut self, body: &[Expr]) -> Result<a::Block> {
        body.iter().map(|expr| self.expr(expr)).collect()
    }
    fn expr(&mut self, e: &Expr) -> Result<a::Expr> {
        use Instruction as I;
        let at = self.span;
        let wrap = |kind| a::Expr { span: at, kind };
        let arg = |value, label: Option<String>, writable: bool| a::Argument {
            label: label.map(|s| name(s, at)),
            marker: writable.then_some(at),
            start: at.start,
            range_end: false,
            value,
        };
        let call = |key: String,
                    receiver: Option<a::Expr>,
                    args: Vec<a::Argument>,
                    effectful: bool| K::Call {
            type_args: vec![],
            receiver: receiver.map(Box::new),
            marker: effectful.then_some(at),
            name: name(key, at),
            args,
            end: at.end,
            chain_end: None,
        };
        Ok(wrap(match &e.op {
            I::Literal(v) => v.kind(at)?,
            I::Load(i) => K::Name(name(local(self.receiver, *i), at)),
            I::Store(place, value) => {
                let mode = if matches!(place.op,I::Load(i) if i==self.slots) {
                    self.slots += 1;
                    a::Assignment::Mutable
                } else {
                    a::Assignment::Plain
                };
                K::Assign {
                    annotation: None,
                    mode,
                    target: Box::new(self.expr(place)?),
                    value: Box::new(self.expr(value)?),
                }
            }
            I::Field(value, i) => {
                let Type::Record(r) = value.ty else {
                    return Err(invalid(at));
                };
                let key = field_name(
                    self.record(r)?.fields.get(*i).ok_or_else(|| invalid(at))?,
                    *i,
                );
                K::Field(Box::new(self.expr(value)?), name(key, at))
            }
            I::Binary(op, left, right) => K::Binary {
                op: *op,
                left: Box::new(self.expr(left)?),
                right: Box::new(self.expr(right)?),
            },
            I::Try(x) => K::Try(Box::new(self.expr(x)?)),
            I::Discard(x) => K::Discard(Box::new(self.expr(x)?)),
            I::If(test, yes, no) => K::If {
                condition: Box::new(self.expr(test)?),
                then: self.block(yes)?,
                otherwise: self.block(no)?,
            },
            I::Print(x) => call(
                "print".into(),
                None,
                vec![arg(self.expr(x)?, None, false)],
                true,
            ),
            I::Construct(i, xs) => {
                let args = self.block(xs)?;
                let r = self.record(*i)?;
                if args.len() != r.fields.len() {
                    return Err(invalid(at));
                }
                call(
                    self.record_name(*i)?,
                    None,
                    args.into_iter()
                        .enumerate()
                        .map(|(j, x)| arg(x, Some(field_name(&r.fields[j], j)), false))
                        .collect(),
                    false,
                )
            }
            I::Call(i, xs) => {
                let mut args = self.block(xs)?.into_iter();
                let f = self
                    .code
                    .functions
                    .get(*i)
                    .filter(|f| f.module == self.module && f.params.len() == xs.len())
                    .ok_or_else(|| invalid(at))?;
                let receiver = if f.receiver {
                    Some(args.next().ok_or_else(|| invalid(at))?)
                } else if let Some(owner) = f.owner {
                    Some(wrap(K::Name(name(self.record_name(owner)?, at))))
                } else {
                    None
                };
                let args = args
                    .zip(f.params.iter().skip(usize::from(f.receiver)))
                    .map(|(x, p)| arg(x, p.label.clone(), p.writable))
                    .collect();
                call(fn_name(f, *i), receiver, args, !f.effects.is_empty())
            }
        }))
    }
}
