//! Lower checked code to a self-contained portable library. The slot table
//! erases internal names. Generic, open or unrepresentable bodies fail here.
use super::{
    super::index::{Checked, Contract, Index},
    pil::*,
};
use crate::{
    Code as DiagnosticCode, Span,
    ast::{Access, Visibility},
    check,
    constant::{self, Constant},
    diagnostic::Result,
    ir::{self, Kind as K, Target, Type as T},
};
use std::collections::BTreeMap;

fn unsupported(at: Span, feature: &str) -> crate::Diagnostic {
    at.issue(
        DiagnosticCode::TYPE,
        format!("portable library cannot represent {feature}"),
    )
}
fn exported(access: Visibility, name: &str) -> Option<String> {
    (access == Visibility::Public).then(|| name.rsplit('.').next().unwrap().to_owned())
}
fn ty(t: T, at: Span) -> Result<Type> {
    Ok(match t {
        T::Int => Type::Int,
        T::Text => Type::String,
        T::Bool => Type::Bool,
        T::Float => Type::Float,
        T::Unit => Type::Unit,
        T::Record(id) => Type::Record(id),
        T::Enum(id) => Type::Enum(id),
        _ => return Err(unsupported(at, "this value type")),
    })
}

fn default_literal(
    expr: Option<&crate::ast::Expr>,
    ty: T,
    constants: &constant::Constants,
) -> Result<Option<Literal>> {
    let Some(expr) = expr else { return Ok(None) };
    let value = constant::resolved(expr, constants)?.for_default(expr, ty)?;
    Ok(Some(match value {
        Constant::Int(x) => Literal::Int(x),
        Constant::Bool(x) => Literal::Bool(x),
        Constant::Float(x) => Literal::Float(x),
        Constant::Text(x) => Literal::String(x.to_string()),
        Constant::Unit => Literal::Unit,
        _ => return Err(unsupported(expr.span, "this default")),
    }))
}

impl Code {
    pub(super) fn compile(index: &Index<'_>, checked: &Checked) -> Result<Self> {
        let m = &checked.module;
        let ir = &checked.program;
        let origin = |at| index.project.locate(at).0.module.clone();
        if let Some(id) = m.entry {
            return Err(unsupported(
                m.functions[id].name.span,
                "an application entry",
            ));
        }
        for symbol in index.symbols.values() {
            if symbol.visibility == Visibility::Public
                && !matches!(
                    symbol.contract,
                    Contract::Record { .. }
                        | Contract::Enum { .. }
                        | Contract::Function { .. }
                        | Contract::Implementation { derived: true, .. }
                )
            {
                return Err(unsupported(symbol.span, "this public declaration"));
            }
        }
        let mut code = Self {
            enums: vec![],
            records: vec![],
            functions: vec![],
        };
        for e in &m.enums {
            let at = e.name.span;
            if !e.generics.is_empty() || e.payloads.iter().any(|p| !p.is_empty()) {
                return Err(unsupported(at, "generic or payload enums"));
            }
            let access = m.visibility(at);
            code.enums.push(Enum {
                visibility: access,
                name: exported(access, &e.name.text),
                module: origin(at),
                variants: e
                    .variants
                    .iter()
                    .map(|v| exported(access, &v.text))
                    .collect(),
            });
        }
        let constants = constant::collect(m)?;
        for (record, layout) in m.records.iter().zip(&ir.records) {
            if !record.generics.is_empty() {
                return Err(unsupported(record.name.span, "a generic record"));
            }
            let mut fields = vec![];
            for (field, cell) in record.fields.iter().zip(&layout.fields) {
                let default = default_literal(field.default.as_ref(), cell.ty, &constants)?;
                fields.push(Field {
                    visibility: field.visibility,
                    name: exported(field.visibility, &field.name.text),
                    writable: field.mutable,
                    ty: ty(cell.ty, field.name.span)?,
                    default,
                });
            }
            let derives = |view: &str| {
                m.implementations.iter().any(|i| {
                    i.derive.is_some()
                        && i.owner.text == record.name.text
                        && i.interface.text == view
                })
            };
            code.records.push(Record {
                encode: derives(crate::derive::ENCODABLE),
                decode: derives(crate::derive::DECODABLE),
                module: origin(record.name.span),
                name: exported(m.visibility(record.name.span), &record.name.text),
                visibility: m.visibility(record.name.span),
                construct: record.init,
                fields,
            });
        }
        let slots = m.functions[..m.generated_from.unwrap_or(m.functions.len())]
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.test_entry())
            .enumerate()
            .map(|(slot, (i, _))| (i, slot))
            .collect::<BTreeMap<_, _>>();
        for &i in slots.keys() {
            let decl = &m.functions[i];
            let f = &ir.functions[i];
            let at = decl.name.span;
            if decl.implementation.is_some() || !decl.generics.is_empty() || decl.requirement() {
                return Err(unsupported(at, "interface and generic bodies"));
            }
            let Contract::Function { forbids, .. } = &index.symbols[&check::key(decl)].contract
            else {
                unreachable!()
            };
            if f.effects.iter().any(|s| s != "Console") {
                return Err(unsupported(at, "this host capability"));
            }
            let params = decl
                .params
                .iter()
                .zip(&f.locals)
                .enumerate()
                .map(|(index, (p, &t))| {
                    if p.access == Access::Take {
                        return Err(unsupported(p.name.span, "take parameters"));
                    }
                    Ok(Param {
                        // Calls to private helpers already bind slots in the compiled body.
                        label: p.label.as_ref().map(|n| {
                            if m.visibility(at) == Visibility::Public {
                                n.text.clone()
                            } else {
                                format!("input{index}")
                            }
                        }),
                        label_required: p.label_required,
                        default: default_literal(p.default.as_ref(), t, &constants)?,
                        writable: p.access == Access::Mut,
                        ty: ty(t, p.name.span)?,
                    })
                })
                .collect::<Result<_>>()?;
            let owner = decl
                .owner
                .as_ref()
                .map(|o| {
                    m.records
                        .iter()
                        .position(|r| r.name.text == o.text)
                        .ok_or_else(|| unsupported(at, "this owner"))
                })
                .transpose()?;
            let context = Encode {
                program: ir,
                func: f,
                slots: &slots,
            };
            let result = if let T::Outcome(i) = f.result {
                ir.outcomes[i].success
            } else {
                f.result
            };
            code.functions.push(Function {
                module: origin(at),
                owner,
                visibility: m.visibility(at),
                writable_locals: f.writable.range(f.params.len()..).copied().collect(),
                name: exported(m.visibility(at), &decl.name.text),
                receiver: owner.is_some() && !decl.type_method(),
                params,
                result: ty(result, at)?,
                fails: f
                    .failures
                    .map(|i| ir.error_sets[i].clone())
                    .unwrap_or_default(),
                effects: f.effects.iter().cloned().collect(),
                no_alloc: forbids.contains("HeapAlloc"),
                body: context.block(&f.body, 0)?,
            });
        }
        Ok(code)
    }
}

struct Encode<'a> {
    program: &'a ir::Module,
    func: &'a ir::Function,
    slots: &'a BTreeMap<usize, usize>,
}

impl Encode<'_> {
    fn block(&self, b: &[ir::Expr], depth: usize) -> Result<Vec<Expr>> {
        b.iter().map(|e| self.expr(e, depth)).collect()
    }

    fn place(&self, p: ir::Place, at: Span) -> Result<Expr> {
        let mut root = self.func.locals[p.slot];
        let mut offset = p.offset;
        let mut value = Expr {
            ty: ty(root, at)?,
            fallible: false,
            op: Instruction::Load(p.slot),
        };
        for _ in 0..=24 {
            if root == p.ty && offset == 0 {
                return Ok(value);
            }
            let T::Record(i) = root else {
                return Err(unsupported(at, "this storage path"));
            };
            let Some((field, member)) =
                self.program.records[i]
                    .fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| {
                        f.offset <= offset && offset < f.offset + self.program.scalars(&f.ty).len()
                    })
            else {
                return Err(unsupported(at, "a zero-width field"));
            };
            root = member.ty;
            offset -= member.offset;
            value = Expr {
                ty: ty(root, at)?,
                fallible: false,
                op: Instruction::Field(Box::new(value), field),
            };
        }
        Err(unsupported(at, "a deeply nested record"))
    }

    fn expr(&self, e: &ir::Expr, depth: usize) -> Result<Expr> {
        use Instruction as I;
        let at = e.span;
        if depth > 24 {
            return Err(unsupported(at, "a deeply nested expression"));
        }
        let sub = |v: &ir::Expr| self.expr(v, depth + 1).map(Box::new);
        let block = |b: &[ir::Expr]| self.block(b, depth + 1);
        let (ty, fallible) = match e.ty {
            ir::Ty::Never => (Type::Never, false),
            ir::Ty::Value(T::Outcome(i)) => (ty(self.program.outcomes[i].success, at)?, true),
            ir::Ty::Value(t) => (ty(t, at)?, false),
        };
        let op = match &e.kind {
            K::Int(n) => I::Literal(Literal::Int(*n)),
            K::Float(n) => I::Literal(Literal::Float(*n)),
            K::Text(s) => I::Literal(Literal::String(s.clone())),
            K::Bool(v) => I::Literal(Literal::Bool(*v)),
            K::Unit => I::Literal(Literal::Unit),
            K::Tag(tag) => {
                let Type::Enum(i) = ty else {
                    return Err(unsupported(at, "this variant type"));
                };
                let ordinal = self.program.enums[i]
                    .variants
                    .iter()
                    .position(|(_, n)| n == tag)
                    .ok_or_else(|| unsupported(at, "this enum variant"))?;
                I::Variant(ordinal)
            }
            K::Switch {
                value,
                arms,
                fallback,
            } => {
                let ir::Ty::Value(T::Enum(i)) = value.ty else {
                    return Err(unsupported(at, "this match subject"));
                };
                let variants = &self.program.enums[i].variants;
                if variants.len() != arms.len() + 1
                    || !arms.iter().zip(variants).all(|((a, _), (_, b))| a == b)
                {
                    return Err(unsupported(at, "this case order"));
                }
                let branches = arms
                    .iter()
                    .map(|(_, b)| block(b))
                    .chain(std::iter::once_with(|| block(fallback)))
                    .collect::<Result<_>>()?;
                I::Switch(sub(value)?, branches)
            }
            K::Fail(v) => I::Fail(sub(v)?),
            K::Get(p) | K::Borrow(p) | K::Move(p) => return self.place(*p, at),
            K::Set(p, x) => I::Store(Box::new(self.place(*p, at)?), sub(x)?),
            K::Binary(op, x, y) => I::Binary(*op, sub(x)?, sub(y)?),
            K::Field(x, offset) => {
                let ir::Ty::Value(T::Record(r)) = x.ty else {
                    return Err(unsupported(at, "this projection"));
                };
                let slot = self.program.records[r]
                    .fields
                    .iter()
                    .position(|f| f.offset == *offset && ir::Ty::Value(f.ty) == e.ty)
                    .ok_or_else(|| unsupported(at, "this projection"))?;
                I::Field(sub(x)?, slot)
            }
            K::If {
                condition,
                then,
                otherwise,
            } => I::If(sub(condition)?, block(then)?, block(otherwise)?),
            K::Try(x) => I::Try(sub(x)?),
            K::Discard(x) => I::Discard(sub(x)?),
            K::Call { target, args, .. } => match target {
                Target::Constructor => {
                    let Type::Record(r) = ty else {
                        return Err(unsupported(at, "this constructor"));
                    };
                    I::Construct(r, block(args)?)
                }
                Target::Function(i) => I::Call(
                    *self
                        .slots
                        .get(i)
                        .ok_or_else(|| unsupported(at, "an open call target"))?,
                    block(args)?,
                ),
                Target::Host(ir::Host::PrintInt | ir::Host::PrintFloat | ir::Host::PrintText) => {
                    I::Print(sub(&args[0])?)
                }
                Target::Proven { op, .. } => I::Binary(*op, sub(&args[0])?, sub(&args[1])?),
                _ => return Err(unsupported(at, "this call target")),
            },
            _ => return Err(unsupported(at, "this instruction")),
        };
        Ok(Expr { ty, fallible, op })
    }
}
