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
        _ => return Err(unsupported(at, "this value type")),
    })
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
                        | Contract::Function { .. }
                        | Contract::Implementation { derived: true, .. }
                )
            {
                return Err(unsupported(symbol.span, "this public declaration"));
            }
        }
        let mut code = Self {
            records: vec![],
            functions: vec![],
        };
        let constants = constant::collect(m)?;
        for (record, layout) in m.records.iter().zip(&ir.records) {
            let mut fields = vec![];
            for (field, cell) in record.fields.iter().zip(&layout.fields) {
                let default = if let Some(value) = &field.default {
                    Some(
                        match constant::evaluate(value, &|n| {
                            constants.get(&n.text).map(|(_, c)| c.clone())
                        })? {
                            Constant::Int(x) => Literal::Int(x),
                            Constant::Bool(x) => Literal::Bool(x),
                            Constant::Float(x) => Literal::Float(x),
                            Constant::Text(x) => Literal::String(x.to_string()),
                            Constant::Unit => Literal::Unit,
                            _ => return Err(unsupported(value.span, "this default")),
                        },
                    )
                } else {
                    None
                };
                fields.push(Field {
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
                construct: record.init == Visibility::Public,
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
            let Contract::Function { fails, forbids, .. } =
                &index.symbols[&check::key(decl)].contract
            else {
                unreachable!()
            };
            if fails.iter().any(|s| !crate::records::builtin_error(s)) {
                return Err(unsupported(at, "custom failure variants"));
            }
            if f.effects.iter().any(|s| s != "Console") {
                return Err(unsupported(at, "this host capability"));
            }
            let params = decl
                .params
                .iter()
                .zip(&f.locals)
                .map(|(p, &t)| {
                    if p.access == Access::Take {
                        return Err(unsupported(p.name.span, "take parameters"));
                    }
                    Ok(Param {
                        label: p.label.as_ref().map(|n| n.text.clone()),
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
                name: exported(m.visibility(at), &decl.name.text),
                receiver: owner.is_some() && !decl.type_method(),
                params,
                result: ty(result, at)?,
                fails: fails.iter().cloned().collect(),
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
        let ir::Ty::Value(t) = e.ty else {
            return Err(unsupported(at, "this control transfer"));
        };
        let (ty, fallible) = match t {
            T::Outcome(i) => (ty(self.program.outcomes[i].success, at)?, true),
            _ => (ty(t, at)?, false),
        };
        let op = match &e.kind {
            K::Int(n) => I::Literal(Literal::Int(*n)),
            K::Float(n) => I::Literal(Literal::Float(*n)),
            K::Text(s) => I::Literal(Literal::String(s.clone())),
            K::Bool(v) => I::Literal(Literal::Bool(*v)),
            K::Unit => I::Literal(Literal::Unit),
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
                    .position(|f| f.offset == *offset && f.ty == t)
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
