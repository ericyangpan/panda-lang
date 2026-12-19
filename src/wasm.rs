//! Binary Wasm lowering. A fallible call leaves its success payload (if any)
//! followed by an i32 tag: 0 for Ok, 1 for Overflow.

use crate::{
    ast::{Op, Type},
    ir::{self, Expr, Kind, Target, Ty},
};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, ImportSection, InstructionSink, MemArg, MemorySection, MemoryType,
    Module, TypeSection, ValType,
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
        Type::Bool | Type::ArrayInt => Some(I32),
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
    let mut data = Vec::new();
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
            .chain(
                f.mutable_params
                    .iter()
                    .filter_map(|&slot| scalar(f.locals[slot])),
            )
            .chain(f.fails.then_some(I32))
            .collect();
        funcs.function(types.len());
        types.ty().function(params, results);
        code.function(&function(f, &mut data));
    }
    let mut module = Module::new();
    module.section(&types).section(&imports).section(&funcs);
    if !data.is_empty() {
        let pages = (data.len() as u64).div_ceil(65536);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: pages,
            maximum: Some(pages),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        module.section(&memories);
    }
    module.section(&exports).section(&code);
    if !data.is_empty() {
        let mut section = DataSection::new();
        section.active(0, &ConstExpr::i32_const(0), data);
        module.section(&section);
    }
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

fn function(f: &ir::Function, data: &mut Vec<u8>) -> Function {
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
    let mut bytes = vec![];
    let mut body = Body {
        w: InstructionSink::new(&mut bytes),
        slots,
        status: next,
        result: f.result,
        mutable_params: &f.mutable_params,
        data,
        temps: vec![I32],
        depth: 0,
    };
    body.block(&f.body, f.result != Type::Unit);
    body.write_back();
    if f.fails {
        body.w.i32_const(0);
    }
    body.w.end();
    let locals = f.locals[f.params..].iter().copied().filter_map(scalar);
    let mut wasm = Function::new_with_locals_types(locals.chain(body.temps));
    wasm.raw(bytes);
    wasm
}

struct Body<'a> {
    w: InstructionSink<'a>,
    slots: Vec<Option<u32>>,
    status: u32,
    result: Type,
    mutable_params: &'a [usize],
    data: &'a mut Vec<u8>,
    temps: Vec<ValType>,
    // Number of Wasm labels above the innermost Panda loop header.
    depth: u32,
}

impl Body<'_> {
    fn temp(&mut self, ty: ValType) -> u32 {
        let slot = self.status + self.temps.len() as u32;
        self.temps.push(ty);
        slot
    }

    fn block(&mut self, block: &ir::Block, keep_tail: bool) {
        for (i, expr) in block.iter().enumerate() {
            self.expr(expr);
            let discard = !keep_tail || i + 1 < block.len();
            if discard && matches!(expr.ty, Ty::Value(Type::Bool | Type::Int | Type::ArrayInt)) {
                self.w.drop();
            }
        }
    }

    // Updated inputs follow the success payload, in parameter order.
    fn write_back(&mut self) {
        for &slot in self.mutable_params {
            if let Some(i) = self.slots[slot] {
                self.w.local_get(i);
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
            Type::Bool | Type::ArrayInt => {
                self.w.i32_const(0);
            }
            Type::Unit => {}
        }
        self.write_back();
        self.w.i32_const(1).return_();
    }

    fn branch(&mut self, ty: Ty, yes: &ir::Block, no: &ir::Block) {
        self.depth += 1;
        self.w.if_(block_type(ty));
        self.block(yes, true);
        self.w.else_();
        self.block(no, true);
        self.w.end();
        self.depth -= 1;
        if ty == Ty::Never {
            // Wasm validation resumes at the end of an if even if both arms return.
            self.w.unreachable();
        }
    }

    fn repeat(&mut self, ty: Ty, control: &ir::Loop, body: &ir::Block, otherwise: &ir::Block) {
        const LOAD: MemArg = MemArg {
            offset: 0,
            align: 2,
            target: wasm_encoder::MemArgTarget::Memory(0),
            ordering: None,
        };
        let outer = self.depth;
        // Evaluate the iterable exactly once. Its private data segment contains
        // a u32 length and packed signed 64-bit elements.
        let cursor = if let ir::Loop::For(_, array) = control {
            // An uncalled function can still contain loads without any literal.
            if self.data.is_empty() {
                self.data.extend(0u32.to_le_bytes());
            }
            let ptr = self.temp(I32);
            let end = self.temp(I32);
            self.expr(array);
            self.w.local_tee(ptr).i32_load(LOAD).i32_const(8).i32_mul();
            self.w.local_get(ptr).i32_const(4).i32_add().local_tee(ptr);
            self.w.i32_add().local_set(end);
            Some((ptr, end))
        } else {
            None
        };

        self.w.block(block_type(ty)).loop_(BlockType::Empty);
        if !matches!(control, ir::Loop::Forever) {
            if let ir::Loop::While(condition) = control {
                self.expr(condition);
                self.w.i32_eqz();
            } else if let Some((ptr, end)) = cursor {
                self.w.local_get(ptr).local_get(end).i32_eq();
            }
            self.w.if_(BlockType::Empty);
            // Natural completion handles break/continue in the *outer* scope.
            self.depth = outer + 3;
            self.block(otherwise, true);
            self.w.br(2).end();
        }
        if let (ir::Loop::For(slot, _), Some((ptr, _))) = (control, cursor) {
            self.w
                .local_get(ptr)
                .i64_load(LOAD)
                .local_set(self.slots[*slot].unwrap());
            // Advance before body evaluation so continue always makes progress.
            self.w.local_get(ptr).i32_const(8).i32_add().local_set(ptr);
        }
        self.depth = 0;
        self.block(body, false);
        self.w.br(0).end().unreachable().end();
        self.depth = outer;
        if ty == Ty::Never {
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
            Kind::Call {
                target,
                args,
                writes,
            } => {
                for arg in args {
                    self.expr(arg);
                }
                self.w.call(match target {
                    Target::Print => PRINT,
                    Target::Function(i) => FIRST_USER + *i as u32,
                });
                let conditional = !writes.is_empty() && matches!(e.ty, Ty::Fallible(_));
                if conditional {
                    self.w.local_set(self.status);
                }
                for &slot in writes.iter().rev() {
                    if let Some(i) = self.slots[slot] {
                        if conditional {
                            // Keep the caller's previous value when the status is nonzero.
                            self.w
                                .local_get(i)
                                .local_get(self.status)
                                .i32_eqz()
                                .select();
                        }
                        self.w.local_set(i);
                    }
                }
                if conditional {
                    self.w.local_get(self.status);
                }
            }
            Kind::Array(elements) => {
                self.w.i32_const(self.data.len() as i32);
                self.data.extend((elements.len() as u32).to_le_bytes());
                for n in elements {
                    self.data.extend(n.to_le_bytes());
                }
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => self.repeat(e.ty, control, body, otherwise),
            Kind::Break(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
                self.w.br(self.depth + 1);
            }
            Kind::Continue => {
                self.w.br(self.depth);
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
