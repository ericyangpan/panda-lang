//! Binary Wasm lowering. A fallible call leaves its success payload (if any)
//! followed by an i32 tag: 0 for Ok, 1 for Overflow.

use crate::{
    ast::{Op, Type},
    ir::{self, Expr, Kind, Target, Ty},
};
use wasm_encoder::{
    BlockType, CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection,
    ImportSection, InstructionSink, Module, TypeSection, ValType,
    ValType::{I32, I64},
};

// Function indices. The import precedes three private arithmetic helpers.
const PRINT: u32 = 0;
const ADD: u32 = 1;
const SUB: u32 = 2;
const MUL: u32 = 3;
const FIRST_USER: u32 = 4;

fn scalar(ty: Type) -> Option<ValType> {
    match ty {
        Type::Int => Some(I64),
        Type::Bool => Some(I32),
        Type::Unit => None,
    }
}

fn block_type(ty: Ty) -> BlockType {
    match ty {
        Ty::Value(t) => scalar(t).map_or(BlockType::Empty, BlockType::Result),
        Ty::Never => BlockType::Empty,
        Ty::Fallible(_) => unreachable!("a fallible value cannot escape a branch"),
    }
}

pub(crate) fn emit(program: &ir::Module) -> Vec<u8> {
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut funcs = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut code = CodeSection::new();

    types.ty().function([I64], []);
    imports.import("panda", "print", EntityType::Function(0));

    types.ty().function([I64, I64], [I64, I32]);
    for op in [Op::Add, Op::Sub, Op::Mul] {
        funcs.function(1);
        code.function(&arithmetic(op));
    }
    let entry = FIRST_USER + program.functions.len() as u32;
    exports.export("_start", ExportKind::Func, entry);
    for f in program.functions.iter().chain([&program.script]) {
        let params: Vec<_> = f.locals[..f.params]
            .iter()
            .copied()
            .filter_map(scalar)
            .collect();
        let results: Vec<_> = scalar(f.result)
            .into_iter()
            .chain(f.fails.then_some(I32))
            .collect();
        funcs.function(types.len());
        types.ty().function(params, results);
        code.function(&function(f));
    }
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&funcs)
        .section(&exports)
        .section(&code);
    module.finish()
}

/// Compute the wrapped bits once. The tag prevents any overflowed bits from
/// being observed as a successful Panda value.
fn arithmetic(op: Op) -> Function {
    let mut f = Function::new([(1, I64)]);
    let mut w = f.instructions();
    w.local_get(0).local_get(1);
    match op {
        Op::Add => {
            // Overflow iff both operands differ in sign from the sum.
            w.i64_add().local_tee(2);
            w.local_get(0).local_get(2).i64_xor();
            w.local_get(1).local_get(2).i64_xor();
            w.i64_and().i64_const(0).i64_lt_s();
        }
        Op::Sub => {
            // Opposite signs and the result changed the sign of the minuend.
            w.i64_sub().local_tee(2);
            w.local_get(0).local_get(1).i64_xor();
            w.local_get(0).local_get(2).i64_xor();
            w.i64_and().i64_const(0).i64_lt_s();
        }
        Op::Mul => {
            // Check whether (wrapped product) / a recovers b. Both possible
            // div_s traps, division by zero and MIN / -1, are excluded first.
            w.i64_mul().local_tee(2);
            w.local_get(0).i64_eqz().if_(BlockType::Result(I32));
            w.i32_const(0);
            w.else_();
            w.local_get(0)
                .i64_const(-1)
                .i64_eq()
                .if_(BlockType::Result(I32));
            w.local_get(1).i64_const(i64::MIN).i64_eq();
            w.else_();
            w.local_get(2)
                .local_get(0)
                .i64_div_s()
                .local_get(1)
                .i64_ne();
            w.end().end();
        }
        _ => unreachable!(),
    }
    w.end();
    f
}

fn function(f: &ir::Function) -> Function {
    // Unit takes no Wasm slot, including when passed to a function.
    let mut next = 0;
    let slots = f
        .locals
        .iter()
        .map(|&t| {
            scalar(t).map(|_| {
                let index = next;
                next += 1;
                index
            })
        })
        .collect();
    let locals = f.locals[f.params..].iter().copied().filter_map(scalar);
    let mut wasm = Function::new_with_locals_types(locals.chain([I32]));
    let mut body = Body {
        w: wasm.instructions(),
        slots,
        status: next,
        result: f.result,
    };
    body.block(&f.body, f.result != Type::Unit);
    if f.fails {
        body.w.i32_const(0);
    }
    body.w.end();
    wasm
}

struct Body<'a> {
    w: InstructionSink<'a>,
    slots: Vec<Option<u32>>,
    status: u32,
    result: Type,
}

impl Body<'_> {
    fn block(&mut self, block: &ir::Block, keep_tail: bool) {
        for (i, expr) in block.iter().enumerate() {
            self.expr(expr);
            let discard = !keep_tail || i + 1 < block.len();
            if discard && matches!(expr.ty, Ty::Value(Type::Bool | Type::Int)) {
                self.w.drop();
            }
        }
    }

    fn fail(&mut self) {
        // Return a placeholder of the enclosing function's type. This may
        // differ from the operation's payload, e.g. try Int in a Bool function.
        match self.result {
            Type::Int => {
                self.w.i64_const(0);
            }
            Type::Bool => {
                self.w.i32_const(0);
            }
            Type::Unit => {}
        }
        self.w.i32_const(1).return_();
    }

    fn branch(&mut self, ty: Ty, yes: &ir::Block, no: &ir::Block) {
        self.w.if_(block_type(ty));
        self.block(yes, true);
        self.w.else_();
        self.block(no, true);
        self.w.end();
        if ty == Ty::Never {
            // Wasm validation resumes at the end of an if even if both arms return.
            self.w.unreachable();
        }
    }

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            Kind::Int(n) => {
                self.w.i64_const(*n);
            }
            Kind::Bool(b) => {
                self.w.i32_const(i32::from(*b));
            }
            Kind::Unit => {}
            Kind::Get(slot) => {
                if let Some(i) = self.slots[*slot] {
                    self.w.local_get(i);
                }
            }
            Kind::Set(slot, value) => {
                self.expr(value);
                if let Some(i) = self.slots[*slot] {
                    self.w.local_set(i);
                }
            }
            Kind::Binary(op, left, right) => {
                self.expr(left);
                self.expr(right);
                match op {
                    Op::Add => self.w.call(ADD),
                    Op::Sub => self.w.call(SUB),
                    Op::Mul => self.w.call(MUL),
                    Op::Less => self.w.i64_lt_s(),
                    Op::Greater => self.w.i64_gt_s(),
                    Op::Equal if left.ty == Ty::Value(Type::Bool) => self.w.i32_eq(),
                    Op::Equal => self.w.i64_eq(),
                };
            }
            Kind::Call(target, args) => {
                for arg in args {
                    self.expr(arg);
                }
                self.w.call(match target {
                    Target::Print => PRINT,
                    Target::Function(i) => FIRST_USER + *i as u32,
                });
            }
            Kind::While { condition, body } => {
                self.w.block(BlockType::Empty).loop_(BlockType::Empty);
                self.expr(condition);
                self.w.i32_eqz().br_if(1);
                self.block(body, false);
                self.w.br(0).end().end();
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition);
                self.branch(e.ty, then, otherwise);
            }
            Kind::Fail => self.fail(),
            Kind::Try(value) => {
                self.expr(value);
                // The if consumes the tag, leaving the success value on the stack.
                self.w.if_(BlockType::Empty);
                self.fail();
                self.w.end();
            }
            Kind::Match {
                value,
                slot,
                ok,
                err,
            } => {
                self.expr(value);
                if value.ty != Ty::Fallible(Type::Unit) {
                    self.w.local_set(self.status);
                    if let Some(i) = slot.and_then(|s| self.slots[s]) {
                        self.w.local_set(i);
                    } else {
                        self.w.drop();
                    }
                    self.w.local_get(self.status);
                }
                self.branch(e.ty, err, ok);
            }
        }
    }
}
