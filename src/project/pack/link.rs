//! Relocate portable operations to declarations in the importing program.
//! The normal checker proves labels, access, types, effects and drop rules.
//! Re-encoding the isolated library must then recover every typed instruction.
use super::{Bundle, Source, Span, pil::*};
use crate::records::BUILTIN_ERRORS;
use crate::{
    Code as ErrorCode, Diagnostic,
    ast::{self as a, Kind as K, Name, Visibility},
    diagnostic::Result,
    parser::Unit,
};
use std::collections::{BTreeMap, BTreeSet};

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
// Non-exported names never enter the public interface. Distinct local
// offsets preserve the two access classes in the normal module resolver.
fn internal(origin: Span, visibility: Visibility) -> Span {
    let at = origin.start + usize::from(visibility == Visibility::Package);
    Span { start: at, end: at }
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
        let object = match &self.object {
            super::Payload::Zlib => return super::sdk::unit(public_span),
            super::Payload::Bridge(plan) => {
                return plan.unit(&self.view.implementation_sha256, public_span);
            }
            super::Payload::Portable(object) => object,
        };
        let code = &object.code;
        let mut cx = Relocate {
            code,
            module: &file.module,
            span: origin,
            receiver: false,
            slots: 0,
            imports: BTreeSet::new(),
            writable_locals: &[],
        };
        for (slot, e) in code
            .enums
            .iter()
            .enumerate()
            .filter(|(_, e)| e.module == file.module)
        {
            if e.name.is_some() != (e.visibility == Visibility::Public)
                || e.name.as_ref().is_some_and(|n| !word(n, false))
                || e.variants.is_empty()
                || e.variants.iter().any(|v| {
                    v.is_some() != e.name.is_some() || v.as_ref().is_some_and(|n| !word(n, false))
                })
            {
                return Err(invalid(origin));
            }
            let i = slot + BUILTIN_ERRORS.len();
            cx.span = e
                .name
                .as_deref()
                .map(public_span)
                .transpose()?
                .unwrap_or_else(|| internal(origin, e.visibility));
            let at = cx.span;
            module.access.insert(at.start, e.visibility);
            module.enums.push(a::Enum {
                name: name(cx.enum_name(i)?, at),
                generics: vec![],
                variants: (0..e.variants.len())
                    .map(|j| cx.variant(i, j))
                    .collect::<Result<_>>()?,
                payloads: vec![vec![]; e.variants.len()],
            });
        }
        for (index, r) in code
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.module == file.module)
        {
            if r.name.is_some() != (r.visibility == Visibility::Public)
                || r.name.as_ref().is_some_and(|n| !word(n, false))
                || r.fields.is_empty()
            {
                return Err(invalid(origin));
            }
            cx.span = r
                .name
                .as_deref()
                .map(public_span)
                .transpose()?
                .unwrap_or_else(|| internal(origin, r.visibility));
            let at = cx.span;
            let fields = r
                .fields
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    if field.name.is_some() != (field.visibility == Visibility::Public)
                        || field.name.as_ref().is_some_and(|n| !word(n, false))
                    {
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
                        visibility: field.visibility,
                        mutable: field.writable,
                        default,
                    })
                })
                .collect::<Result<_>>()?;
            module.access.insert(at.start, r.visibility);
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
                generics: vec![],
                name: name(cx.record_name(index)?, at),
                init: r.construct,
                fields,
            });
        }
        for (index, f) in code
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.module == file.module)
        {
            if f.name.is_some() != (f.visibility == Visibility::Public)
                || f.owner
                    .is_some_and(|i| code.records.get(i).is_none_or(|r| r.module != f.module))
                || f.name
                    .as_ref()
                    .is_some_and(|s| !word(s, true) || s == "main" || s.starts_with("test_"))
                || f.body.is_empty()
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
                internal(origin, f.visibility)
            };
            cx.span = at;
            cx.receiver = f.receiver;
            cx.slots = f.params.len();
            cx.writable_locals = &f.writable_locals;
            let mut seen_labels = std::collections::BTreeSet::new();
            let mut named = false;
            let mut defaults = false;
            let params = f
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let receiver = f.receiver && i == 0;
                    if receiver != p.label.is_none()
                        || p.label
                            .as_ref()
                            .is_some_and(|s| !word(s, false) || !seen_labels.insert(s))
                        || receiver && (p.label_required || p.default.is_some())
                        || named && !p.label_required
                        || defaults && p.default.is_none()
                        || p.default.is_some() && p.writable
                    {
                        return Err(invalid(at));
                    }
                    named |= p.label_required;
                    defaults |= p.default.is_some();
                    Ok(a::Parameter {
                        name: name(local(f.receiver, i), at),
                        label: p.label.as_ref().map(|n| name(n, at)),
                        label_required: p.label_required,
                        default: p
                            .default
                            .as_ref()
                            .map(|v| v.kind(at).map(|kind| a::Expr { kind, span: at }))
                            .transpose()?,
                        access: if p.writable {
                            a::Access::Mut
                        } else {
                            a::Access::Value
                        },
                        ty: cx.ty(p.ty)?,
                    })
                })
                .collect::<Result<_>>()?;
            module.access.insert(at.start, f.visibility);
            module.functions.push(a::Function {
                binding: None,
                owner_parameters: 0,
                generics: vec![],
                bounds: BTreeMap::new(),
                owner: owner.map(|s| name(s, at)),
                implementation: None,
                name: name(key, at),
                params,
                result: cx.ty(f.result)?,
                result_span: Some(at),
                fails: f
                    .fails
                    .iter()
                    .map(|&i| cx.enum_name(i).map(|n| name(n, at)))
                    .collect::<Result<_>>()?,
                effects: f.effects.iter().map(|n| name(n, at)).collect(),
                forbids: f
                    .no_alloc
                    .then(|| name("HeapAlloc", at))
                    .into_iter()
                    .collect(),
                body: cx.block(&f.body)?,
            });
        }
        let mut imports: Vec<_> = cx
            .imports
            .into_iter()
            .map(|(owner, member)| {
                let path = if owner.is_empty() {
                    file.package.as_str()
                } else {
                    owner.as_str()
                };
                path.split('.')
                    .map(|s| name(s, origin))
                    .chain(std::iter::once(name(member, origin)))
                    .collect()
            })
            .collect();
        if !module.implementations.is_empty() {
            imports.push(vec![name("std", origin), name("json", origin)]);
        }
        Ok(Unit { module, imports })
    }
}

struct Relocate<'a> {
    code: &'a Code,
    module: &'a str,
    span: Span,
    receiver: bool,
    slots: usize,
    imports: BTreeSet<(String, String)>,
    writable_locals: &'a [usize],
}
impl<'a> Relocate<'a> {
    // Reconstruct normal imports. Relocation cannot bypass the source
    // checker's package visibility or introduce dependencies on other packages.
    fn import(&mut self, owner: &str, key: String) -> String {
        if owner != self.module {
            self.imports.insert((owner.to_owned(), key.clone()));
        }
        key
    }
    fn enumeration(&self, i: usize) -> Result<&'a Enum> {
        i.checked_sub(BUILTIN_ERRORS.len())
            .and_then(|id| self.code.enums.get(id))
            .filter(|e| e.module == self.module || e.visibility != Visibility::Private)
            .ok_or_else(|| invalid(self.span))
    }
    fn enum_name(&mut self, i: usize) -> Result<String> {
        if let Some(&(s, _)) = BUILTIN_ERRORS.get(i) {
            return Ok(s.into());
        }
        let e = self.enumeration(i)?;
        Ok(self.import(
            &e.module,
            e.name.clone().unwrap_or_else(|| format!("$enum{i}")),
        ))
    }
    fn variant(&mut self, i: usize, j: usize) -> Result<Name> {
        if j == 0
            && let Some(&(s, _)) = BUILTIN_ERRORS.get(i)
        {
            return Ok(name(s, self.span));
        }
        self.enum_name(i)?;
        let v = self
            .enumeration(i)?
            .variants
            .get(j)
            .ok_or_else(|| invalid(self.span))?;
        Ok(name(
            v.clone().unwrap_or_else(|| format!("$case{i}_{j}")),
            self.span,
        ))
    }
    fn record(&self, i: usize) -> Result<&'a Record> {
        self.code
            .records
            .get(i)
            .filter(|r| r.module == self.module || r.visibility != Visibility::Private)
            .ok_or_else(|| invalid(self.span))
    }
    fn record_name(&mut self, i: usize) -> Result<String> {
        let r = self.record(i)?;
        Ok(self.import(
            &r.module,
            r.name.clone().unwrap_or_else(|| format!("$record{i}")),
        ))
    }
    fn ty(&mut self, t: Type) -> Result<a::Type> {
        Ok(match t {
            Type::Int => a::Type::Int,
            Type::Unit => a::Type::Unit,
            Type::Never => return Err(invalid(self.span)),
            Type::Enum(i) => a::Type::Named(name(self.enum_name(i)?, self.span)),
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
            I::Variant(j) => {
                let Type::Enum(i) = e.ty else {
                    return Err(invalid(at));
                };
                K::Name(self.variant(i, *j)?)
            }
            I::Fail(inner) => K::Fail(Box::new(self.expr(inner)?)),
            I::Switch(value, cases) => {
                let Type::Enum(i) = value.ty else {
                    return Err(invalid(at));
                };
                let value = Box::new(self.expr(value)?);
                let mut arms = Vec::with_capacity(cases.len());
                for (j, body) in cases.iter().enumerate() {
                    let pattern = a::Pattern {
                        name: self.variant(i, j)?,
                        fields: vec![],
                    };
                    arms.push((pattern, self.block(body)?));
                }
                K::Switch { value, arms }
            }
            I::Load(i) => K::Name(name(local(self.receiver, *i), at)),
            I::Store(place, value) => {
                let mode = if matches!(place.op,I::Load(i) if i==self.slots) {
                    let writable = self.writable_locals.binary_search(&self.slots).is_ok();
                    self.slots += 1;
                    if writable {
                        a::Assignment::Mutable
                    } else {
                        a::Assignment::Immutable
                    }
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
                    .filter(|f| {
                        (f.module == self.module || f.visibility != Visibility::Private)
                            && f.params.len() == xs.len()
                    })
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
                let mut key = fn_name(f, *i);
                if f.owner.is_none() {
                    key = self.import(&f.module, key);
                }
                call(key, receiver, args, !f.effects.is_empty())
            }
        }))
    }
}
