//! Binary Wasm lowering. A fallible call leaves its success payload (if any)
//! followed by an i32 tag: 0 for Ok, 1 for Overflow and a distinct tag per user error.

mod arrays;
mod json;
mod numeric;
mod search;
mod storage;
mod text;
mod values;
use crate::Span;
pub(crate) use storage::{COUNTERS, site_counters};
pub(crate) type Sites = Vec<(Span, &'static str)>;
use storage::{HEADER, Op as HeapOp, Storage};

use crate::{
    ast::Op,
    ir::{self, Expr, Host, Kind, Place, Ty, Type},
};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, ImportSection, InstructionSink, MemArg, MemorySection, MemoryType,
    Module, TypeSection, ValType,
    ValType::{I32, I64},
};

// Only import the host operations used by the program. Private arithmetic
// helpers immediately follow the imports, before user-defined functions.
const ARITHMETIC: [Op; 6] = [Op::Add, Op::Sub, Op::Mul, Op::Div, Op::Floor, Op::Mod];

type Import = (&'static str, &'static [ValType], &'static [ValType]);

fn abi(host: Host) -> &'static [Import] {
    match host {
        Host::Standard(crate::standard::Op::ParseDecimal) => {
            &[("invoke", &[I32, I32], &[I64, I64, I32])]
        }
        Host::Standard(op) if !op.uses_memory() => &[(
            "invoke",
            &[I64, I64, I32, I32, I32, I32, I32, I32],
            &[I64, I32],
        )],
        Host::Standard(_) => &[
            (
                "invoke",
                &[I64, I64, I32, I32, I32, I32, I32, I32],
                &[I64, I32],
            ),
            ("copy", &[I32, I32], &[]),
            ("next", &[], &[I64]),
            ("push", &[I64, I32, I32], &[]),
        ],
        Host::Json => &[
            (
                "invoke",
                &[I32, I64, I64, I32, I32, I32, I32],
                &[I64, I64, I32],
            ),
            ("copy", &[I32, I32], &[]),
            ("next", &[], &[I64]),
            ("push", &[I64, I32, I32], &[]),
        ],
        Host::PrintInt => &[("print", &[I64], &[])],
        Host::PrintFloat => &[("print_float", &[I64], &[])],
        Host::PrintDecimal => &[("print_decimal", &[I64, I64], &[])],
        Host::DecimalArithmetic => &[(
            "decimal_arithmetic",
            &[I64, I64, I64, I64, I32, I32],
            &[I64, I64, I32],
        )],
        Host::DecimalCompare => &[("decimal_compare", &[I64, I64, I64, I64], &[I32])],
        Host::DecimalToInt => &[("decimal_to_int", &[I64, I64, I32], &[I64, I32])],
        Host::DecimalToFloat => &[("decimal_to_float", &[I64, I64, I32], &[I64, I32])],
        Host::FloatToDecimal => &[("float_to_decimal", &[I64, I32], &[I64, I64, I32])],
        Host::PrintText => &[("print_text", &[I32, I32], &[])],
        Host::CreateFile => &[("file_create", &[I32, I32, I32, I32], &[I32])],
        Host::ReadFile => &[
            ("file_read", &[I32, I32], &[I32]),
            ("text_copy", &[I32, I32], &[]),
        ],
        Host::ReadFileBytes => &[
            ("file_read_bytes", &[I32, I32], &[I32]),
            ("bytes_copy", &[I32, I32], &[]),
        ],
        Host::NetworkRequest => &[
            ("network_request", &[I32, I32], &[I32]),
            ("text_copy", &[I32, I32], &[]),
        ],
        Host::ReadLine => &[
            ("stdin_line_size", &[], &[I32]),
            ("stdin_copy", &[I32, I32], &[]),
        ],
        Host::ReadStdin => &[
            ("stdin_size", &[], &[I32]),
            ("stdin_copy", &[I32, I32], &[]),
        ],
    }
}

// Record constructors concatenate the fields on the operand stack. Locals,
// call parameters and multiple results use the same declaration order.
fn layout(ty: Type, program: &ir::Module) -> Vec<ValType> {
    let scalars = program.scalars(&ty);
    scalars
        .iter()
        .filter_map(|t| match t {
            Type::Int
            | Type::Float
            | Type::Domain { text: false, .. }
            | Type::ViewInt
            | Type::ViewRows(_)
            | Type::ViewByte
            | Type::Scalars
            | Type::Graphemes => Some(I64),
            Type::Bool
            | Type::Text
            | Type::Domain { text: true, .. }
            | Type::ArrayText
            | Type::Array(_)
            | Type::OwnedArray(_)
            | Type::ArrayInt
            | Type::BufferInt
            | Type::BufferRows(_)
            | Type::BufferByte
            | Type::Parameter(_)
            | Type::Enum(_)
            | Type::Errors(_) => Some(I32),
            Type::Unit => None,
            Type::Decimal | Type::Record(_) | Type::Choice(_) | Type::Outcome(_) => {
                unreachable!("record layout must be flat")
            }
        })
        .collect()
}

fn iteration_stride(ty: Ty, program: &ir::Module) -> i32 {
    match ty {
        Ty::Value(
            Type::Array(id) | Type::OwnedArray(id) | Type::ViewRows(id) | Type::BufferRows(id),
        ) => (program.scalars(&program.elements[id]).len().max(1) * 8) as i32,
        Ty::Value(
            Type::BufferByte | Type::ViewByte | Type::Scalars | Type::Graphemes | Type::Text,
        ) => 1,
        _ => 8,
    }
}

const DECIMAL_TYPE: u32 = 1;
const FIRST_RECORD_TYPE: u32 = 2;

fn block_type(ty: Ty, program: &ir::Module) -> BlockType {
    match ty {
        Ty::Value(Type::Decimal) => BlockType::FunctionType(DECIMAL_TYPE),
        Ty::Value(Type::Record(id) | Type::Choice(id)) => {
            BlockType::FunctionType(FIRST_RECORD_TYPE + id as u32)
        }
        Ty::Value(
            Type::Int
            | Type::Float
            | Type::Domain { text: false, .. }
            | Type::ViewInt
            | Type::ViewRows(_)
            | Type::ViewByte
            | Type::Scalars
            | Type::Graphemes,
        ) => BlockType::Result(I64),
        Ty::Value(
            Type::Bool
            | Type::Text
            | Type::Domain { text: true, .. }
            | Type::ArrayText
            | Type::Array(_)
            | Type::OwnedArray(_)
            | Type::ArrayInt
            | Type::BufferInt
            | Type::BufferRows(_)
            | Type::BufferByte
            | Type::Parameter(_)
            | Type::Enum(_)
            | Type::Errors(_),
        ) => BlockType::Result(I32),
        Ty::Value(Type::Unit) | Ty::Never => BlockType::Empty,
        Ty::Value(Type::Outcome(id)) => {
            BlockType::FunctionType(FIRST_RECORD_TYPE + (program.records.len() + id) as u32)
        }
    }
}

pub(crate) fn emit(program: &ir::Module, profile: bool) -> Vec<u8> {
    emit_with_tests(program, profile, &[])
}

pub(crate) fn emit_with_tests(
    program: &ir::Module,
    profile: bool,
    tests: &[(usize, &str)],
) -> Vec<u8> {
    module(program, profile, tests, None)
}

pub(crate) fn instrument(program: &ir::Module, sites: &mut Sites) -> Vec<u8> {
    module(program, true, &[], Some(sites))
}

fn module(
    program: &ir::Module,
    profile: bool,
    tests: &[(usize, &str)],
    mut sites: Option<&mut Sites>,
) -> Vec<u8> {
    let mut data = Vec::new();
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut funcs = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut code = CodeSection::new();

    types.ty().function([I64, I64], [I64, I32]);
    for op in ARITHMETIC {
        funcs.function(0);
        code.function(&arithmetic(op));
    }
    debug_assert_eq!(types.len(), DECIMAL_TYPE);
    types.ty().function([], [I64, I64]);
    debug_assert_eq!(types.len(), FIRST_RECORD_TYPE);
    let fields = |t| layout(t, program);
    for id in 0..program.records.len() {
        types.ty().function([], fields(Type::Record(id)));
    }
    for id in 0..program.outcomes.len() {
        types.ty().function([], fields(Type::Outcome(id)));
    }
    for &host in &program.hosts {
        let namespace = match host {
            Host::Standard(_) => "panda.std",
            Host::Json => "panda.json",
            Host::DecimalArithmetic
            | Host::DecimalCompare
            | Host::DecimalToInt
            | Host::DecimalToFloat
            | Host::FloatToDecimal => "panda.math",
            Host::PrintInt
            | Host::PrintText
            | Host::PrintFloat
            | Host::PrintDecimal
            | Host::ReadFile
            | Host::ReadFileBytes
            | Host::CreateFile
            | Host::NetworkRequest
            | Host::ReadStdin
            | Host::ReadLine => "panda",
        };
        for &(name, params, results) in abi(host) {
            let index = types.len();
            types
                .ty()
                .function(params.iter().copied(), results.iter().copied());
            let name = match (host, name) {
                (Host::Standard(op), "invoke") => op.contract().name,
                _ => name,
            };
            imports.import(namespace, name, EntityType::Function(index));
        }
    }
    if program.hosts.iter().any(|h| {
        matches!(h,Host::Standard(op) if op.uses_memory())
            || matches!(
                h,
                Host::Json
                    | Host::PrintText
                    | Host::ReadStdin
                    | Host::ReadLine
                    | Host::ReadFile
                    | Host::ReadFileBytes
                    | Host::CreateFile
                    | Host::NetworkRequest
            )
    }) {
        exports.export("memory", ExportKind::Memory, 0);
    }
    let test_assert = (!tests.is_empty()).then(|| {
        let import = imports.len();
        let index = types.len();
        types.ty().function([I32, I64, I64], []);
        imports.import("panda.test", "assert", EntityType::Function(index));
        import
    });
    let first_user = imports.len() + ARITHMETIC.len() as u32;
    let after_functions = first_user + program.functions.len() as u32;
    let storage = Storage {
        unicode: program
            .unicode
            .then(|| storage::segments::layout(&mut data, program.graphemes)),
        test_assert,
        base: after_functions,
        imports: imports.len(),
        profile,
    };
    if let Some(entry) = program.entry
        && tests.is_empty()
    {
        exports.export("_start", ExportKind::Func, first_user + entry as u32);
    }
    for &(index, name) in tests {
        exports.export(name, ExportKind::Func, first_user + index as u32);
    }
    let mut search = false;
    for (index, f) in program.functions.iter().enumerate() {
        let params: Vec<_> = f.locals[..f.params.len()]
            .iter()
            .copied()
            .flat_map(fields)
            .collect();
        let results: Vec<_> = fields(f.result)
            .into_iter()
            .chain(
                f.mutable_params
                    .iter()
                    .flat_map(|&slot| fields(f.locals[slot])),
            )
            .chain(f.fails.then_some(I32))
            .collect();
        funcs.function(types.len());
        types.ty().function(params, results);
        code.function(&function(
            f,
            program,
            &mut data,
            storage,
            &mut search,
            sites
                .as_deref_mut()
                .filter(|_| !program.library.contains_key(&index)),
        ));
    }
    #[cfg(test)]
    if crate::sdk_audit::enabled() && data.is_empty() {
        data.extend(storage::static_header(0));
    }
    if profile && data.is_empty() {
        data.extend(storage::static_header(0));
    }
    if !data.is_empty() {
        storage.functions(&mut types, &mut funcs, &mut code, data.len(), search);
    }
    let mut module = Module::new();
    module.section(&types).section(&imports).section(&funcs);
    if !data.is_empty() {
        // WebAssembly initializes the free-list heads to zero. Keep them
        // outside the data segment so they cost no bytes in the module.
        let heap = data.len() + storage::POOL_BYTES;
        let pages = (heap as u64).div_ceil(65536);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: pages,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        module.section(&memories);
        module.section(&storage.globals(heap, &mut exports, sites.map_or(0, |s| s.len())));
    }
    module.section(&exports).section(&code);
    if !data.is_empty() {
        let mut section = DataSection::new();
        section.active(0, &ConstExpr::i32_const(0), data);
        module.section(&section);
    }
    if !program.entry_errors.is_empty() && tests.is_empty() {
        module.section(&wasm_encoder::CustomSection {
            name: "panda.failures".into(),
            data: serde_json::to_vec(&program.entry_errors).unwrap().into(),
        });
    }
    module.finish()
}

/// Compute the wrapped bits once. The tag prevents any overflowed bits from
/// being observed as a successful Panda value.
fn arithmetic(op: Op) -> Function {
    if matches!(op, Op::Div | Op::Floor | Op::Mod) {
        return division(op);
    }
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

fn division(op: Op) -> Function {
    use crate::numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION, OVERFLOW};
    let mut f = Function::new([(1, I64)]);
    let mut w = f.instructions();
    w.local_get(1).i64_eqz().if_(BlockType::Empty);
    w.i64_const(0).i32_const(DIVISION_BY_ZERO).return_().end();
    // rem_s is defined for MIN % -1. Only div_s can overflow here.
    if op != Op::Mod {
        w.local_get(0).i64_const(i64::MIN).i64_eq();
        w.local_get(1)
            .i64_const(-1)
            .i64_eq()
            .i32_and()
            .if_(BlockType::Empty);
        w.i64_const(0).i32_const(OVERFLOW).return_().end();
    }
    w.local_get(0).local_get(1).i64_rem_s().local_set(2);
    if op == Op::Div {
        w.local_get(2).i64_const(0).i64_ne().if_(BlockType::Empty);
        w.i64_const(0).i32_const(INEXACT_DIVISION).return_().end();
        w.local_get(0).local_get(1).i64_div_s();
    } else {
        // A non-integral negative quotient truncates one above the floor.
        w.local_get(2).i64_const(0).i64_ne();
        w.local_get(0)
            .local_get(1)
            .i64_xor()
            .i64_const(0)
            .i64_lt_s()
            .i32_and();
        w.if_(BlockType::Result(I64));
        if op == Op::Mod {
            w.local_get(2).local_get(1).i64_add().else_().local_get(2);
        } else {
            w.local_get(0)
                .local_get(1)
                .i64_div_s()
                .i64_const(1)
                .i64_sub();
            w.else_().local_get(0).local_get(1).i64_div_s();
        }
        w.end();
    }
    w.i32_const(0).end();
    f
}

fn function(
    f: &ir::Function,
    program: &ir::Module,
    data: &mut Vec<u8>,
    storage: Storage,
    search: &mut bool,
    sites: Option<&mut Sites>,
) -> Function {
    let mut next = 0;
    let slots = f
        .locals
        .iter()
        .map(|&ty| {
            let start = next;
            next += layout(ty, program).len() as u32;
            start..next
        })
        .collect();
    let mut bytes = vec![];
    let mut body = Body {
        w: InstructionSink::new(&mut bytes),
        slots,
        program,
        status: next,
        result: f.result,
        mutable_params: &f.mutable_params,
        direct_params: &f.direct_params,
        drops: &f.drops,
        pending: vec![],
        storage,
        search,
        sites,
        data,
        temps: vec![I32],
        active: vec![],
        free_i32: vec![],
        free_i64: vec![],
        depth: 0,
    };
    body.block(&f.body, f.result != Type::Unit);
    body.cleanup(false);
    body.write_back();
    if f.fails {
        body.w.i32_const(0);
    }
    body.w.end();
    let locals = f.locals[f.params.len()..]
        .iter()
        .flat_map(|&t| layout(t, program));
    let mut wasm = Function::new_with_locals_types(locals.chain(body.temps));
    wasm.raw(bytes);
    wasm
}

struct Body<'a> {
    w: InstructionSink<'a>,
    slots: Vec<std::ops::Range<u32>>,
    program: &'a ir::Module,
    status: u32,
    result: Type,
    mutable_params: &'a [usize],
    direct_params: &'a std::collections::BTreeSet<usize>,
    drops: &'a [Place],
    pending: Vec<u32>,
    storage: Storage,
    search: &'a mut bool,
    sites: Option<&'a mut Sites>,
    data: &'a mut Vec<u8>,
    temps: Vec<ValType>,
    active: Vec<(u32, ValType)>,
    free_i32: Vec<u32>,
    free_i64: Vec<u32>,
    // Number of Wasm labels above the innermost Panda loop header.
    depth: u32,
}

impl Body<'_> {
    fn host_index(&self, host: Host) -> u32 {
        debug_assert!(self.program.hosts.contains(&host));
        self.program
            .hosts
            .range(..host)
            .map(|&op| abi(op).len() as u32)
            .sum()
    }

    fn range(&self, place: Place) -> std::ops::Range<u32> {
        let start = self.slots[place.slot].start + place.offset as u32;
        start..start + layout(place.ty, self.program).len() as u32
    }

    fn available(&mut self, ty: ValType) -> &mut Vec<u32> {
        match ty {
            I32 => &mut self.free_i32,
            I64 => &mut self.free_i64,
            _ => unreachable!(),
        }
    }

    fn temp(&mut self, ty: ValType) -> u32 {
        let slot = self.available(ty).pop().unwrap_or_else(|| {
            let index = self.status + self.temps.len() as u32;
            self.temps.push(ty);
            index
        });
        self.active.push((slot, ty));
        slot
    }

    fn block(&mut self, block: &ir::Block, keep_tail: bool) {
        for (i, expr) in block.iter().enumerate() {
            self.expr(expr);
            let discard = !keep_tail || i + 1 < block.len();
            if discard && let Ty::Value(ty) = expr.ty {
                self.discard(ty);
            }
        }
    }

    // Updated inputs follow the success payload, in parameter order.
    fn write_back(&mut self) {
        for &slot in self.mutable_params {
            for i in self.slots[slot].clone() {
                self.w.local_get(i);
            }
        }
    }

    fn inactive(&mut self, ty: Type) {
        for scalar in layout(ty, self.program) {
            if scalar == I64 {
                self.w.i64_const(0);
            } else {
                self.w.i32_const(0);
            }
        }
    }

    fn fail(&mut self) {
        self.inactive(self.result);
        self.write_back();
        self.cleanup(true);
        self.w.local_get(self.status).return_();
    }

    fn branch(&mut self, expr: &Expr, yes: &ir::Block, no: &ir::Block) {
        self.depth += 1;
        self.w.if_(block_type(expr.ty, self.program));
        #[cfg(test)]
        crate::sdk_audit::outcome(&mut self.w, expr.span, true);
        self.block(yes, true);
        self.w.else_();
        #[cfg(test)]
        crate::sdk_audit::outcome(&mut self.w, expr.span, false);
        self.block(no, true);
        self.w.end();
        self.depth -= 1;
        if expr.ty == Ty::Never {
            // Wasm validation resumes at the end of an if even if both arms return.
            self.w.unreachable();
        }
    }

    fn repeat(&mut self, expr: &Expr, control: &ir::Loop, body: &ir::Block, otherwise: &ir::Block) {
        const LOAD: MemArg = MemArg {
            offset: 0,
            align: 2,
            target: wasm_encoder::MemArgTarget::Memory(0),
            ordering: None,
        };
        let outer = self.depth;
        // Evaluate once and hold the source through every iteration. Direct
        // word loops own the original string in place of a temporary array.
        let mut word = None;
        let cursor = if let ir::Loop::For(_, values) = control {
            let array = if let Some(text) = values.word_source() {
                word = Some((self.temp(I32), self.temp(I32)));
                text
            } else {
                values.as_ref()
            };
            self.ensure_memory();
            let ptr = self.temp(I32);
            let end = self.temp(I32);
            self.expr(array);
            let root = if matches!(array.ty,Ty::Value(t) if t.view()) {
                let view = self.temp(I64);
                self.w.local_tee(view).i32_wrap_i64().local_set(ptr);
                self.w
                    .local_get(view)
                    .i64_const(32)
                    .i64_shr_u()
                    .i32_wrap_i64();
                None
            } else {
                let handle = self.temp(I32);
                self.w
                    .local_tee(handle)
                    .i32_const(HEADER)
                    .i32_add()
                    .local_set(ptr);
                self.w.local_get(handle).i32_load(storage::COUNT);
                if matches!(array.kind, Kind::Borrow(_)) {
                    None
                } else {
                    self.pending.push(handle);
                    Some(handle)
                }
            };
            let stride = iteration_stride(array.ty, self.program);
            self.w
                .i32_const(stride)
                .i32_mul()
                .local_get(ptr)
                .i32_add()
                .local_set(end);
            Some((ptr, end, root))
        } else {
            None
        };

        self.w
            .block(block_type(expr.ty, self.program))
            .loop_(BlockType::Empty);
        if !matches!(control, ir::Loop::Forever) {
            if let ir::Loop::While(condition) = control {
                self.expr(condition);
                self.w.i32_eqz();
            } else if let Some((ptr, end, _)) = cursor {
                self.w.local_get(ptr).local_get(end);
                if let Some((start, stop)) = word {
                    self.heap(HeapOp::NextWord);
                    self.w
                        .local_set(ptr)
                        .local_set(stop)
                        .local_tee(start)
                        .i32_eqz();
                } else {
                    self.w.i32_eq();
                }
            }
            self.w.if_(BlockType::Empty);
            // Natural completion handles break/continue in the *outer* scope.
            self.depth = outer + 3;
            if let Some((_, _, Some(root))) = cursor {
                self.release_local(root);
                self.w.i32_const(0).local_set(root);
            }
            #[cfg(test)]
            crate::sdk_audit::outcome(&mut self.w, expr.span, false);
            self.block(otherwise, true);
            self.w.br(2).end();
        }
        if let (ir::Loop::For(slot, values), Some((ptr, end, _))) = (control, cursor) {
            let dest = self.slots[*slot].start;
            let scan = matches!(values.ty, Ty::Value(Type::Scalars | Type::Graphemes));
            if let Some((start, stop)) = word {
                self.release_local(dest);
                self.w.local_get(start).local_get(stop);
                self.storage_call(values.span, "words", HeapOp::CopyText);
                self.w.local_set(dest);
            } else if scan {
                self.release_local(dest);
                self.w
                    .local_get(ptr)
                    .local_get(ptr)
                    .local_get(end)
                    .i32_const(i32::from(values.ty == Ty::Value(Type::Graphemes)));
                self.heap(HeapOp::NextSegment);
                self.w.local_tee(ptr);
                self.storage_call(values.span, "segment", HeapOp::CopyText);
                self.w.local_set(dest);
            } else if let Ty::Value(
                Type::Array(id) | Type::OwnedArray(id) | Type::ViewRows(id) | Type::BufferRows(id),
            ) = values.ty
            {
                self.bind_item(*slot, self.program.elements[id], ptr);
            } else if matches!(values.ty, Ty::Value(Type::ArrayText)) {
                self.release_local(dest);
                self.w.local_get(ptr).i32_load(LOAD);
                self.heap(HeapOp::Retain);
                self.w.local_set(dest);
            } else if matches!(values.ty,Ty::Value(t) if t.byte_storage()) {
                self.w
                    .local_get(ptr)
                    .i64_load8_u(MemArg { align: 0, ..LOAD })
                    .local_set(dest);
            } else {
                self.w.local_get(ptr).i64_load(LOAD).local_set(dest);
            }
            // Advance before body evaluation so continue always makes progress.
            if !scan && word.is_none() {
                let stride = iteration_stride(values.ty, self.program);
                self.w
                    .local_get(ptr)
                    .i32_const(stride)
                    .i32_add()
                    .local_set(ptr);
            }
        }
        self.depth = 0;
        #[cfg(test)]
        crate::sdk_audit::outcome(&mut self.w, expr.span, true);
        self.block(body, false);
        self.w.br(0).end().unreachable().end();
        self.depth = outer;
        if let Some((_, _, Some(root))) = cursor {
            self.pending.pop();
            self.release_local(root);
        }
        if expr.ty == Ty::Never {
            self.w.unreachable();
        }
    }

    fn expr(&mut self, e: &Expr) {
        #[cfg(test)]
        crate::sdk_audit::mark(&mut self.w, e.span);
        // A child leaves its result on the operand stack. Its scratch
        // registers can be reused by the next sibling, even in a long block.
        let mark = self.active.len();
        self.emit_expr(e);
        while self.active.len() > mark {
            let (slot, ty) = self.active.pop().unwrap();
            self.available(ty).push(slot);
        }
    }

    fn emit_expr(&mut self, e: &Expr) {
        match &e.kind {
            Kind::Decimal(bits) => {
                self.w
                    .i64_const(*bits as i64)
                    .i64_const((*bits >> 64) as i64);
            }
            Kind::Float(bits) => {
                self.w.i64_const(*bits as i64);
            }
            Kind::Int(n) => {
                self.w.i64_const(*n);
            }
            Kind::Text(text) => self.text_literal(text),
            Kind::Bool(b) => {
                self.w.i32_const(i32::from(*b));
            }
            Kind::Unit => {}
            Kind::Get(place) | Kind::Borrow(place) | Kind::Move(place) => {
                self.load(*place, &e.kind);
            }
            Kind::Set(place, value) => {
                self.expr(value);
                self.store(*place);
            }
            Kind::Field(source, offset) => {
                // Project a temporary, evaluating its producer exactly once.
                self.expr(source);
                let (Ty::Value(full), Ty::Value(field)) = (source.ty, e.ty) else {
                    unreachable!()
                };
                let width = layout(field, self.program).len();
                let mut keep = vec![];
                for (i, t) in layout(full, self.program).into_iter().enumerate().rev() {
                    if (*offset..*offset + width).contains(&i) {
                        let temp = self.temp(t);
                        self.w.local_set(temp);
                        keep.push(temp);
                    } else {
                        self.discard(self.program.scalars(&full)[i]);
                    }
                }
                for i in keep.into_iter().rev() {
                    self.w.local_get(i);
                }
            }
            Kind::Binary(op, left, right) if left.ty == Ty::Value(Type::Float) => {
                self.expr(left);
                self.w.f64_reinterpret_i64();
                self.expr(right);
                self.w.f64_reinterpret_i64();
                match op {
                    Op::Add => self.w.f64_add().i64_reinterpret_f64(),
                    Op::Sub => self.w.f64_sub().i64_reinterpret_f64(),
                    Op::Mul => self.w.f64_mul().i64_reinterpret_f64(),
                    Op::Div => self.w.f64_div().i64_reinterpret_f64(),
                    Op::Less => self.w.f64_lt(),
                    Op::LessEqual => self.w.f64_le(),
                    Op::Greater => self.w.f64_gt(),
                    Op::GreaterEqual => self.w.f64_ge(),
                    Op::Equal => self.w.f64_eq(),
                    _ => unreachable!(),
                };
            }
            Kind::Binary(op, left, right) => {
                self.expr(left);
                self.expr(right);
                match op {
                    Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Floor | Op::Mod => {
                        let index = ARITHMETIC.iter().position(|item| item == op).unwrap();
                        self.w.call(self.storage.imports + index as u32)
                    }
                    Op::LessEqual => self.w.i64_le_s(),
                    Op::GreaterEqual => self.w.i64_ge_s(),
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
            } => self.call(e.span, *target, args, writes),
            Kind::Array(elements) => {
                self.ensure_memory();
                self.w.i32_const(self.data.len() as i32);
                self.data.extend(storage::static_header(elements.len()));
                for n in elements {
                    self.data.extend(n.to_le_bytes());
                }
            }
            Kind::Loop {
                control,
                body,
                otherwise,
            } => self.repeat(e, control, body, otherwise),
            Kind::Break(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
                self.w.br(self.depth + 1);
            }
            Kind::Continue => {
                self.w.br(self.depth);
            }
            Kind::Unreachable => {
                self.w.unreachable();
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => {
                self.expr(condition);
                self.branch(e, then, otherwise);
            }
            Kind::Tag(code) => {
                self.w.i32_const(*code);
            }
            Kind::Fail(error) => {
                self.expr(error);
                self.w.local_set(self.status);
                self.fail();
            }
            Kind::Switch {
                value,
                arms,
                fallback,
            } => {
                self.expr(value);
                let tag = self.temp(I32);
                self.w.local_set(tag);
                // An error handle retains its path through binding and
                // propagation. Pattern discrimination uses only the class.
                if self.program.hosts.contains(&Host::Json) {
                    self.w
                        .local_get(tag)
                        .i32_const(0)
                        .i32_lt_s()
                        .if_(BlockType::Empty)
                        .local_get(tag)
                        .i32_const(255)
                        .i32_and()
                        .local_set(tag)
                        .end();
                }
                self.w.block(block_type(e.ty, self.program));
                self.depth += 1;
                for (code, block) in arms {
                    self.w
                        .local_get(tag)
                        .i32_const(*code)
                        .i32_eq()
                        .if_(BlockType::Empty);
                    self.depth += 1;
                    self.block(block, true);
                    self.depth -= 1;
                    self.w.br(1).end();
                }
                self.block(fallback, true);
                self.depth -= 1;
                self.w.end();
                if e.ty == Ty::Never {
                    self.w.unreachable();
                }
            }
            Kind::Sequence(body) => self.block(body, true),
            Kind::Discard(value) => {
                self.expr(value);
                if let Ty::Value(ty) = value.ty {
                    self.discard(ty);
                }
            }
            Kind::Try(_) if self.json_join(e) => {}
            Kind::Try(value) => {
                self.expr(value);
                // The if consumes the tag, leaving the success value on the stack.
                self.w.local_tee(self.status).if_(BlockType::Empty);
                #[cfg(test)]
                crate::sdk_audit::outcome(&mut self.w, e.span, false);
                self.fail();
                self.w.end();
                #[cfg(test)]
                crate::sdk_audit::outcome(&mut self.w, e.span, true);
            }
            Kind::Match {
                error_slot,
                value,
                slot,
                ok,
                err,
            } => {
                self.expr(value);
                let Ty::Value(Type::Outcome(id)) = value.ty else {
                    unreachable!()
                };
                self.w.local_set(self.status);
                let success = self.program.outcomes[id].success;
                if let Some(slot) = slot {
                    self.store(Place::new(*slot, 0, success));
                } else {
                    self.discard(success);
                }
                self.w.local_get(self.status);
                if let Some(slot) = error_slot {
                    self.w.local_tee(self.slots[*slot].start);
                }
                self.branch(e, err, ok);
            }
        }
    }
}
