use crate::Code;
use crate::{
    Span,
    ast::{self, Name, Op, Type, Type::*},
    diagnostic::Result,
    ir::{self, Expr, Kind, Target, Ty, Ty::*},
};
use serde_json::json;
use std::collections::HashMap;

struct Signature {
    target: Target,
    params: Vec<(Type, bool)>,
    result: Ty,
    console: bool,
    span: Option<Span>,
}

type Signatures<'a> = HashMap<&'a str, Signature>;

pub(crate) fn lower(module: &ast::Module) -> Result<ir::Module> {
    let mut signatures = Signatures::new();
    signatures.insert(
        "print",
        Signature {
            target: Target::Print,
            params: vec![(Int, false)],
            result: Value(Unit),
            console: true,
            span: None,
        },
    );
    for (index, f) in module.functions.iter().enumerate() {
        let signature = Signature {
            target: Target::Function(index),
            params: f.params.iter().map(|p| (p.ty, p.mutable)).collect(),
            result: if f.fails {
                Fallible(f.result)
            } else {
                Value(f.result)
            },
            console: f.console,
            span: Some(f.name.span),
        };
        if let Some(previous) = signatures.insert(&f.name.text, signature) {
            let error = f.name.span.issue(
                Code::DUPLICATE,
                format!("duplicate function '{}'", f.name.text),
            );
            return Err(match previous.span {
                Some(first) => error.note(first, "first declared here"),
                None => f
                    .name
                    .span
                    .issue(Code::DUPLICATE, "'print' is a built-in function"),
            });
        }
    }
    let mut functions = Vec::new();
    for f in &module.functions {
        let mut checker = Checker::new(&signatures, f.fails, f.console);
        let mut mutable_params = vec![];
        for param in &f.params {
            let slot = checker.declare(&param.name, param.ty, param.mutable)?;
            if param.mutable {
                mutable_params.push(slot);
            }
        }
        let body = checker.block(&f.body)?;
        let ty = tail(&body);
        if ty != Never && ty != Value(f.result) {
            return Err(f
                .body
                .last()
                .unwrap()
                .span
                .issue(
                    Code::TYPE,
                    format!("'{}' must return {:?}, found {ty}", f.name.text, f.result),
                )
                .note(f.name.span, "function declared here"));
        }
        functions.push(ir::Function {
            locals: checker.locals,
            params: f.params.len(),
            mutable_params,
            result: f.result,
            fails: f.fails,
            body,
        });
    }
    // Script permissions never flow into a named function.
    let mut entry = Checker::new(&signatures, false, true);
    let body = entry.block(&module.script)?;
    let script = ir::Function {
        locals: entry.locals,
        params: 0,
        mutable_params: vec![],
        result: Unit,
        fails: false,
        body,
    };
    Ok(ir::Module { functions, script })
}

fn tail(block: &ir::Block) -> Ty {
    block.last().map_or(Value(Unit), |e| e.ty)
}

fn join(span: Span, a: (&ast::Block, &ir::Block), b: (&ast::Block, &ir::Block)) -> Result<Ty> {
    match (tail(a.1), tail(b.1)) {
        (Never, t) | (t, Never) => Ok(t),
        (x, y) if x == y => Ok(x),
        (x, _) if b.0.is_empty() => {
            Err(span.issue(Code::CONTROL, format!("an if producing {x} requires else")))
        }
        (x, y) => Err(b
            .0
            .last()
            .unwrap()
            .span
            .issue(
                Code::TYPE,
                format!("incompatible branch results: {x} and {y}"),
            )
            .note(
                a.0.last().unwrap().span,
                format!("this branch produces {x}"),
            )),
    }
}

#[derive(Clone, Copy)]
struct Local {
    slot: usize,
    declared: Span,
    mutable: bool,
}

struct Checker<'a> {
    signatures: &'a Signatures<'a>,
    fails: bool,
    console: bool,
    locals: Vec<Type>,
    scopes: Vec<HashMap<String, Local>>,
    loops: Vec<Option<(Ty, Span)>>,
    active_writes: Vec<(usize, Span)>,
}

impl<'a> Checker<'a> {
    fn new(signatures: &'a Signatures, fails: bool, console: bool) -> Self {
        Self {
            signatures,
            fails,
            console,
            locals: vec![],
            scopes: vec![HashMap::new()],
            loops: vec![],
            active_writes: vec![],
        }
    }

    fn lookup(&self, name: &Name) -> Option<Local> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name.text).copied())
    }

    fn declare(&mut self, name: &Name, ty: Type, mutable: bool) -> Result<usize> {
        if let Some(original) = self.lookup(name) {
            return Err(name
                .span
                .issue(
                    Code::DUPLICATE,
                    format!("duplicate binding '{}'", name.text),
                )
                .note(original.declared, "already bound here"));
        }
        let slot = self.locals.len();
        self.locals.push(ty);
        self.scopes.last_mut().unwrap().insert(
            name.text.clone(),
            Local {
                slot,
                declared: name.span,
                mutable,
            },
        );
        Ok(slot)
    }

    fn block(&mut self, source: &ast::Block) -> Result<ir::Block> {
        self.scopes.push(HashMap::new());
        let mut body = vec![];
        for line in source {
            if tail(&body) == Never {
                return Err(line
                    .span
                    .issue(Code::CONTROL, "unreachable after unconditional exit"));
            }
            body.push(self.value(line)?);
        }
        self.scopes.pop();
        Ok(body)
    }

    fn value(&mut self, source: &ast::Expr) -> Result<Expr> {
        let expr = self.expr(source)?;
        if matches!(expr.ty, Fallible(_)) {
            return Err(source.span.issue(Code::UNHANDLED, format!(
                "unhandled {}: use match or propagate with try in a function declaring 'fails Overflow'", expr.ty
            )));
        }
        Ok(expr)
    }

    fn expect(&mut self, source: &ast::Expr, ty: Type) -> Result<Expr> {
        let expr = self.value(source)?;
        if expr.ty != Value(ty) {
            return Err(source
                .span
                .issue(Code::TYPE, format!("expected {ty:?}, found {}", expr.ty))
                .with(json!({"expected":format!("{ty:?}"),"actual":expr.ty.to_string()})));
        }
        Ok(expr)
    }

    fn fallible(&mut self, source: &ast::Expr, span: Span, keyword: &str) -> Result<(Expr, Type)> {
        let expr = self.expr(source)?;
        let Fallible(ty) = expr.ty else {
            return Err(span.issue(
                Code::PROPAGATION,
                format!(
                    "{keyword} requires a fallible expression, found {}",
                    expr.ty
                ),
            ));
        };
        Ok((expr, ty))
    }

    fn propagate(&self, span: Span) -> Result<()> {
        if !self.fails {
            return Err(span.issue(Code::PROPAGATION, "propagation requires 'fails Overflow' on a named function; handle the result with match here"));
        }
        Ok(())
    }

    fn loop_expr(
        &mut self,
        span: Span,
        control: &ast::Loop,
        body: &ast::Block,
        otherwise: &ast::Block,
    ) -> Result<Expr> {
        self.scopes.push(HashMap::new());
        let control = match control {
            ast::Loop::Forever => ir::Loop::Forever,
            ast::Loop::While(test) => ir::Loop::While(Box::new(self.expect(test, Bool)?)),
            ast::Loop::For(name, source) => {
                let array = self.expect(source, ArrayInt)?;
                let slot = self.declare(name, Int, false)?;
                ir::Loop::For(slot, Box::new(array))
            }
        };
        self.loops.push(None);
        let body = self.block(body)?;
        let exit = self.loops.pop().unwrap();
        self.scopes.pop();
        let fallback = self.block(otherwise)?;
        let natural = if matches!(control, ir::Loop::Forever) {
            Never
        } else {
            tail(&fallback)
        };
        let ty = if let Some((ty, at)) = exit {
            if ty != natural && natural != Never {
                if otherwise.is_empty() {
                    return Err(at
                        .issue(
                            Code::CONTROL,
                            "break with a value requires an else branch for natural completion",
                        )
                        .note(span, "loop starts here"));
                }
                return Err(otherwise
                    .last()
                    .unwrap()
                    .span
                    .issue(
                        Code::TYPE,
                        format!("incompatible loop results: {ty} and {natural}"),
                    )
                    .note(at, "break result here"));
            }
            ty
        } else {
            natural
        };
        Ok(Expr {
            ty,
            kind: Kind::Loop {
                control,
                body,
                otherwise: fallback,
            },
        })
    }

    fn call(&mut self, name: &Name, marker: Option<Span>, args: &[ast::Argument]) -> Result<Expr> {
        let Some(sig) = self.signatures.get(name.text.as_str()) else {
            return Err(name
                .span
                .issue(Code::UNKNOWN, format!("unknown function '{}'", name.text)));
        };
        if args.len() != sig.params.len() {
            return Err(name.span.issue(
                Code::ARITY,
                format!(
                    "'{}' expects {} argument(s), found {}",
                    name.text,
                    sig.params.len(),
                    args.len()
                ),
            ));
        }
        match (sig.console, marker) {
            (true, None) => {
                return Err(name
                    .span
                    .issue(Code::MARKER, format!("call to '{}' requires do", name.text))
                    .with(json!({"requiredEffects":["Console"]})));
            }
            (false, Some(at)) => {
                return Err(at.issue(
                    Code::PURE,
                    format!("pure call to '{}' cannot use do", name.text),
                ));
            }
            (true, _) if !self.console => {
                return Err(name.span.issue(
                    Code::EFFECT,
                    format!(
                        "call to '{}' requires 'uses Console' on the enclosing function",
                        name.text
                    ),
                ));
            }
            _ => {}
        }

        let before = self.active_writes.len();
        let mut values = Vec::new();
        for (arg, &(ty, mutable)) in args.iter().zip(&sig.params) {
            if mutable != arg.marker.is_some() {
                let msg = if mutable {
                    "mutable argument requires mut"
                } else {
                    "unexpected mut on a value argument"
                };
                return Err(arg
                    .marker
                    .unwrap_or(arg.value.span)
                    .issue(Code::MUTATION, msg));
            }
            let value = self.expect(&arg.value, ty)?;
            if mutable {
                let ast::Kind::Name(binding) = &arg.value.kind else {
                    return Err(arg
                        .value
                        .span
                        .issue(Code::MUTATION, "mut requires a writable binding"));
                };
                let local = self.lookup(binding).unwrap();
                if !local.mutable {
                    return Err(binding
                        .span
                        .issue(Code::MUTATION, "cannot pass an immutable binding as mut")
                        .note(local.declared, "immutable binding declared here"));
                }
                if let Some((_, at)) = self
                    .active_writes
                    .iter()
                    .find(|(slot, _)| *slot == local.slot)
                {
                    return Err(binding
                        .span
                        .issue(Code::MUTATION, "overlapping mutable arguments")
                        .note(*at, "first mutable argument here"));
                }
                self.active_writes.push((local.slot, binding.span));
            }
            values.push(value);
        }
        let writes = self
            .active_writes
            .drain(before..)
            .map(|(slot, _)| slot)
            .collect();
        Ok(Expr {
            ty: sig.result,
            kind: Kind::Call {
                target: sig.target,
                args: values,
                writes,
            },
        })
    }

    fn expr(&mut self, source: &ast::Expr) -> Result<Expr> {
        use ast::Kind as A;
        let span = source.span;
        let (ty, kind) = match &source.kind {
            A::Int(n) => (Value(Int), Kind::Int(*n)),
            A::Array(values) => (Value(ArrayInt), Kind::Array(values.clone())),
            A::Bool(b) => (Value(Bool), Kind::Bool(*b)),
            A::Unit => (Value(Unit), Kind::Unit),
            A::Name(name) => {
                let Some(local) = self.lookup(name) else {
                    if self.signatures.contains_key(name.text.as_str()) {
                        return Err(span.issue(
                            Code::TYPE,
                            format!("function '{}' requires parentheses", name.text),
                        ));
                    }
                    return Err(
                        span.issue(Code::UNKNOWN, format!("unknown binding '{}'", name.text))
                    );
                };
                (Value(self.locals[local.slot]), Kind::Get(local.slot))
            }
            A::Assign {
                mutable,
                name,
                value,
            } => {
                let (slot, rhs) = if !mutable && let Some(local) = self.lookup(name) {
                    if !local.mutable {
                        return Err(name
                            .span
                            .issue(
                                Code::MUTATION,
                                format!("cannot assign to immutable binding '{}'", name.text),
                            )
                            .note(local.declared, "immutable binding declared here"));
                    }
                    (local.slot, self.expect(value, self.locals[local.slot])?)
                } else {
                    let rhs = self.value(value)?;
                    let Value(ty) = rhs.ty else {
                        return Err(span.issue(Code::TYPE, "binding requires a value"));
                    };
                    (self.declare(name, ty, *mutable)?, rhs)
                };
                (Value(Unit), Kind::Set(slot, Box::new(rhs)))
            }
            A::Binary { op, left, right } => {
                let left = self.value(left)?;
                let (operand, output) = match op {
                    Op::Equal if left.ty == Value(Bool) => (Bool, Value(Bool)),
                    Op::Less | Op::Greater | Op::Equal => (Int, Value(Bool)),
                    Op::Add | Op::Sub | Op::Mul => (Int, Fallible(Int)),
                };
                if left.ty != Value(operand) {
                    return Err(span.issue(
                        Code::TYPE,
                        format!("expected {operand:?} operand, found {}", left.ty),
                    ));
                }
                let right = self.expect(right, operand)?;
                (output, Kind::Binary(*op, Box::new(left), Box::new(right)))
            }
            A::Call { marker, name, args } => return self.call(name, *marker, args),
            A::Try(inner) => {
                let (expr, ty) = self.fallible(inner, span, "try")?;
                self.propagate(span)?;
                (Value(ty), Kind::Try(Box::new(expr)))
            }
            A::Fail => {
                self.propagate(span)?;
                (Never, Kind::Fail)
            }
            A::Loop {
                control,
                body,
                otherwise,
            } => {
                return self.loop_expr(span, control, body, otherwise);
            }
            A::Break(value) => {
                let value = value
                    .as_ref()
                    .map(|v| self.value(v).map(Box::new))
                    .transpose()?;
                let ty = value.as_ref().map_or(Value(Unit), |v| v.ty);
                let Some(exit) = self.loops.last_mut() else {
                    return Err(span.issue(Code::CONTROL, "break outside a loop"));
                };
                if let Some((previous, at)) = *exit {
                    if ty != previous {
                        return Err(span
                            .issue(
                                Code::TYPE,
                                format!("incompatible break results: {previous} and {ty}"),
                            )
                            .note(at, "first break here"));
                    }
                } else {
                    *exit = Some((ty, span));
                }
                (Never, Kind::Break(value))
            }
            A::Continue => {
                if self.loops.is_empty() {
                    return Err(span.issue(Code::CONTROL, "continue outside a loop"));
                }
                (Never, Kind::Continue)
            }
            A::If {
                condition,
                then,
                otherwise,
            } => {
                let condition = Box::new(self.expect(condition, Bool)?);
                let yes = self.block(then)?;
                let no = self.block(otherwise)?;
                let ty = join(span, (then, &yes), (otherwise, &no))?;
                (
                    ty,
                    Kind::If {
                        condition,
                        then: yes,
                        otherwise: no,
                    },
                )
            }
            A::Match {
                value,
                binding,
                ok,
                err,
            } => {
                let (expr, success) = self.fallible(value, span, "match")?;
                self.scopes.push(HashMap::new());
                let slot = binding
                    .as_ref()
                    .map(|name| self.declare(name, success, false))
                    .transpose()?;
                let yes = self.block(ok)?;
                self.scopes.pop();
                let no = self.block(err)?;
                let ty = join(span, (ok, &yes), (err, &no))?;
                (
                    ty,
                    Kind::Match {
                        value: Box::new(expr),
                        slot,
                        ok: yes,
                        err: no,
                    },
                )
            }
        };
        Ok(Expr { ty, kind })
    }
}
