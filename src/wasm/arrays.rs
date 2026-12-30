//! Arrays use one row per initialized element. Owned handles form a
//! contiguous prefix in storage, so the allocator can visit children without
//! a compiler-provided callback. PIL and stack order remain declaration order.
use super::*;
use crate::ir::Collection;
use wasm_encoder::ValType;

struct Lane {
    offset: u64,
    ty: ValType,
    managed: bool,
}

struct Row {
    lanes: Vec<Lane>,
    words: i32,
    descriptor: i32,
}

impl Row {
    fn new(program: &ir::Module, item: Type) -> Self {
        let scalars = program.scalars(&item);
        let words = scalars.len().max(1) as i32;
        let handles = scalars.iter().filter(|s| s.managed()).count() as i32;
        let mut next = [handles, 0];
        let lanes = scalars
            .iter()
            .zip(layout(item, program))
            .map(|(s, ty)| {
                let managed = s.managed();
                let word = &mut next[usize::from(managed)];
                let offset = *word as u64 * 8;
                *word += 1;
                Lane {
                    offset,
                    ty,
                    managed,
                }
            })
            .collect();
        let descriptor = if handles == 0 {
            0
        } else {
            ((handles - 1) << 16) | (words * 8)
        };
        Self {
            lanes,
            words,
            descriptor,
        }
    }

    fn temps(&self, body: &mut Body<'_>) -> Vec<u32> {
        self.lanes.iter().map(|s| body.temp(s.ty)).collect()
    }

    fn write(&self, body: &mut Body<'_>, ptr: u32, start: u64, temps: &[u32], replace: bool) {
        for (&slot, lane) in temps.iter().zip(&self.lanes).rev() {
            let address = storage::field(start + lane.offset);
            body.w.local_set(slot);
            if replace && lane.managed {
                body.w.local_get(ptr).i32_load(address);
                body.heap(HeapOp::Release);
            }
            body.w.local_get(ptr).local_get(slot);
            if lane.ty == I32 {
                body.w.i64_extend_i32_u();
            }
            body.w.i64_store(address);
        }
    }

    fn load(&self, body: &mut Body<'_>, ptr: u32, start: u64) {
        for lane in &self.lanes {
            let address = storage::field(start + lane.offset);
            body.w.local_get(ptr);
            if lane.ty == I32 {
                body.w.i32_load(address);
            } else {
                body.w.i64_load(address);
            }
            if lane.managed {
                body.heap(HeapOp::Retain);
            }
        }
    }
}

impl Body<'_> {
    pub(super) fn elements(&mut self, span: Span, item: Type, args: &[Expr]) {
        let row = Row::new(self.program, item);
        let root = self.temp(I32);
        self.w.i32_const(args.len() as i32 * row.words);
        self.storage_call(span, "array", HeapOp::Alloc);
        self.w
            .local_tee(root)
            .i32_const(row.descriptor)
            .i32_store(storage::STRIDE);
        let temps = row.temps(self);
        self.pending.push(root);
        for (i, expr) in args.iter().enumerate() {
            self.expr(expr);
            row.write(
                self,
                root,
                HEADER as u64 + i as u64 * row.words as u64 * 8,
                &temps,
                false,
            );
            // A later argument may fail. Only release fully initialized rows.
            self.w
                .local_get(root)
                .i32_const(i as i32 + 1)
                .i32_store(storage::COUNT);
        }
        self.pending.pop();
        self.w.local_get(root);
    }

    pub(super) fn append(&mut self, span: Span, args: &[Expr], place: Place, item: Type) {
        let row = Row::new(self.program, item);
        let temps = row.temps(self);
        let root = self.range(place).start;
        let ptr = self.temp(I32);
        let index = self.temp(I32);
        self.expr(&args[1]);
        let pending = self.pending.len();
        for (&slot, lane) in temps.iter().zip(&row.lanes).rev() {
            self.w.local_set(slot);
            if lane.managed {
                self.pending.push(slot);
            }
        }
        self.w.local_get(root).i32_const(row.words);
        self.expr(&args[2]);
        self.pending.truncate(pending);
        self.storage_call(span, "append!", HeapOp::GrowArray);
        self.w
            .local_tee(root)
            .local_get(root)
            .i32_load(storage::COUNT)
            .local_tee(index)
            .i32_const(row.words * 8)
            .i32_mul()
            .i32_add()
            .local_set(ptr);
        for &slot in &temps {
            self.w.local_get(slot);
        }
        row.write(self, ptr, HEADER as u64, &temps, false);
        self.w
            .local_get(root)
            .local_get(index)
            .i32_const(1)
            .i32_add()
            .i32_store(storage::COUNT);
    }

    pub(super) fn bind_item(&mut self, slot: usize, item: Type, ptr: u32) {
        Row::new(self.program, item).load(self, ptr, 0);
        self.store(Place::new(slot, 0, item));
    }

    pub(super) fn array_operation(
        &mut self,
        span: Span,
        op: Collection,
        args: &[Expr],
        writes: &[Place],
        item: Type,
    ) {
        let row = Row::new(self.program, item);
        let root = self.temp(I32);
        self.expr(&args[0]);
        self.w.local_set(root);
        let owned = !matches!(args[0].kind, Kind::Borrow(_));
        if owned {
            self.pending.push(root);
        }
        if op == Collection::Length {
            self.w
                .local_get(root)
                .i32_load(storage::COUNT)
                .i64_extend_i32_u();
        } else {
            let index = self.temp(I64);
            let ptr = self.temp(I32);
            self.expr(&args[1]);
            self.w.local_set(index);
            let address = |body: &mut Body<'_>| {
                body.w
                    .local_get(root)
                    .local_get(index)
                    .i32_wrap_i64()
                    .i32_const(row.words * 8)
                    .i32_mul()
                    .i32_add()
                    .local_set(ptr);
            };
            match op {
                Collection::Read => {
                    let tag = self.temp(I32);
                    self.w
                        .local_get(index)
                        .local_get(root)
                        .i32_load(storage::COUNT)
                        .i64_extend_i32_u()
                        .i64_ge_u()
                        .local_tee(tag)
                        .if_(block_type(Ty::Value(item), self.program));
                    self.inactive(item);
                    self.w.else_();
                    address(self);
                    row.load(self, ptr, HEADER as u64);
                    self.w.end().local_get(tag);
                }
                Collection::Write => {
                    let temps = row.temps(self);
                    self.expr(&args[2]);
                    for &t in temps.iter().rev() {
                        self.w.local_set(t);
                    }
                    self.w.local_get(root).local_get(index);
                    self.storage_call(span, "set!", HeapOp::PrepareWrite);
                    self.w.local_set(self.status).local_set(root);
                    self.w.local_get(self.status).if_(BlockType::Empty);
                    for (&t, lane) in temps.iter().zip(&row.lanes) {
                        if lane.managed {
                            self.release_local(t);
                        }
                    }
                    self.w.else_();
                    address(self);
                    for &t in &temps {
                        self.w.local_get(t);
                    }
                    row.write(self, ptr, HEADER as u64, &temps, true);
                    let target = self.range(writes[0]).start;
                    self.w
                        .local_get(root)
                        .local_set(target)
                        .end()
                        .local_get(self.status);
                }
                _ => unreachable!(),
            }
        }
        if owned {
            self.pending.pop();
            self.release_local(root);
        }
    }
}
