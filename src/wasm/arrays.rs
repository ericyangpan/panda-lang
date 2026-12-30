//! Storage uses one row per initialized element. Owned handles form a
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
    pub(super) fn allocate_collection(
        &mut self,
        span: Span,
        storage_type: Type,
        checked: bool,
        args: &[Expr],
    ) {
        let element = storage_type
            .row_element(&self.program.elements)
            .expect("verified collection");
        let row = Row::new(self.program, element);
        let count = self.temp(I64);
        let root = self.temp(I32);
        let fill = args.len() == 2;
        let values = if fill { row.temps(self) } else { Vec::new() };
        self.expr(&args[0]);
        self.w.local_set(count);
        if fill {
            self.expr(&args[1]);
            for &slot in values.iter().rev() {
                self.w.local_set(slot);
            }
        }
        if checked {
            self.w.local_get(count).i64_const(ir::MAX_LENGTH).i64_gt_u();
            if storage_type == Type::BufferByte {
                self.w
                    .local_get(values[0])
                    .i64_const(255)
                    .i64_gt_u()
                    .i32_or();
            }
            self.w.if_(BlockType::Empty);
            self.w
                .i32_const(0)
                .local_set(root)
                .i32_const(crate::records::BOUNDS_TAG)
                .local_set(self.status);
            self.w.else_();
        }
        self.w.local_get(count);
        if fill && element == Type::Int {
            self.w.local_get(values[0]);
            let op = if storage_type == Type::BufferByte {
                HeapOp::NewBytes
            } else {
                HeapOp::New
            };
            self.storage_call(span, "new", op);
            self.w.local_set(root);
        } else {
            // Check representability before narrowing the product to i32.
            // A host capacity failure is distinct from a bad logical count.
            let max = i64::from(storage::MAX_WORDS) / i64::from(row.words);
            if max < ir::MAX_LENGTH {
                self.w
                    .local_get(count)
                    .i64_const(max)
                    .i64_gt_u()
                    .if_(BlockType::Empty)
                    .unreachable()
                    .end();
            }
            self.w.i32_wrap_i64().i32_const(row.words).i32_mul();
            self.storage_call(span, "new", HeapOp::Alloc);
            self.w
                .local_tee(root)
                .i32_const(row.descriptor)
                .i32_store(storage::STRIDE);
            if fill {
                self.w
                    .local_get(root)
                    .local_get(count)
                    .i32_wrap_i64()
                    .i32_store(storage::COUNT);
                self.fill_rows(&row, root, &values);
            }
        }
        if checked {
            self.w.i32_const(0).local_set(self.status).end();
        }
        // The initializer is evaluated once even for zero length and for
        // a refused request. Every initialized row owns a separate retain.
        for (&slot, lane) in values.iter().zip(&row.lanes) {
            if lane.managed {
                self.release_local(slot);
            }
        }
        self.w.local_get(root);
        if checked {
            self.w.local_get(self.status);
        }
    }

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

    pub(super) fn trim_last(&mut self, span: Span, place: Place) {
        let item = place.ty.array_element(&self.program.elements).unwrap();
        let row = Row::new(self.program, item);
        let root = self.range(place).start;
        let count = self.temp(I32);
        // An empty array stays shared. Otherwise detach once, preserving
        // the initialized prefix and any aliases of its managed children.
        self.w
            .local_get(root)
            .i32_load(storage::COUNT)
            .local_tee(count)
            .if_(BlockType::Empty)
            .local_get(root)
            .i32_const(row.words);
        self.storage_call(span, "pop!", HeapOp::Unique);
        self.w
            .local_tee(root)
            .local_get(count)
            .i32_const(1)
            .i32_sub()
            .local_tee(count)
            .i32_store(storage::COUNT);
        // Spare capacity has no owners. Release every handle in the removed
        // row now, before a later append can initialize that slot again.
        if row.descriptor != 0 {
            let ptr = self.temp(I32);
            self.w
                .local_get(root)
                .local_get(count)
                .i32_const(row.words * 8)
                .i32_mul()
                .i32_add()
                .local_set(ptr);
            for lane in row.lanes.iter().filter(|lane| lane.managed) {
                self.w
                    .local_get(ptr)
                    .i32_load(storage::field(HEADER as u64 + lane.offset));
                self.heap(HeapOp::Release);
            }
        }
        self.w.end();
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

    /// The destination is unique and has no live children. The initializer
    /// owns one reference to each of its handles across the whole loop.
    fn fill_rows(&mut self, row: &Row, root: u32, values: &[u32]) {
        let cursor = self.temp(I32);
        let end = self.temp(I32);
        self.w
            .local_get(root)
            .local_tee(cursor)
            .local_get(root)
            .i32_load(storage::COUNT)
            .i32_const(row.words * 8)
            .i32_mul()
            .i32_add()
            .local_set(end);
        self.w.block(BlockType::Empty).loop_(BlockType::Empty);
        self.w.local_get(cursor).local_get(end).i32_eq().br_if(1);
        for (&slot, lane) in values.iter().zip(&row.lanes) {
            self.w.local_get(slot);
            if lane.managed {
                self.heap(HeapOp::Retain);
            }
        }
        row.write(self, cursor, HEADER as u64, values, false);
        self.w
            .local_get(cursor)
            .i32_const(row.words * 8)
            .i32_add()
            .local_set(cursor)
            .br(0)
            .end()
            .end();
    }

    pub(super) fn row_operation(
        &mut self,
        span: Span,
        op: Collection,
        args: &[Expr],
        writes: &[Place],
        item: Type,
    ) {
        let row = Row::new(self.program, item);
        let root = self.temp(I32);
        let view = matches!(args[0].ty, Ty::Value(t) if t.view());
        self.expr(&args[0]);
        if op == Collection::Read {
            let count = self.temp(I64);
            let index = self.temp(I64);
            let ptr = self.temp(I32);
            let tag = self.temp(I32);
            let owned = !view && !matches!(args[0].kind, Kind::Borrow(_));
            if view {
                let packed = self.temp(I64);
                self.w
                    .local_tee(packed)
                    .i32_wrap_i64()
                    .local_set(root)
                    .local_get(packed)
                    .i64_const(32)
                    .i64_shr_u()
                    .local_set(count);
            } else {
                self.w
                    .local_tee(root)
                    .i32_load(storage::COUNT)
                    .i64_extend_i32_u()
                    .local_set(count);
            }
            if owned {
                self.pending.push(root);
            }
            self.expr(&args[1]);
            self.w
                .local_tee(index)
                .local_get(count)
                .i64_ge_u()
                .local_tee(tag)
                .if_(block_type(Ty::Value(item), self.program));
            self.inactive(item);
            self.w.else_();
            self.w
                .local_get(root)
                .local_get(index)
                .i32_wrap_i64()
                .i32_const(row.words * 8)
                .i32_mul()
                .i32_add()
                .local_set(ptr);
            row.load(self, ptr, if view { 0 } else { HEADER as u64 });
            self.w.end().local_get(tag);
            if owned {
                self.pending.pop();
                self.release_local(root);
            }
            return;
        }

        self.w.local_set(root);
        let target = self.range(writes[0]).start;
        let temps = row.temps(self);
        match op {
            Collection::Fill => {
                self.expr(&args[1]);
                for &t in temps.iter().rev() {
                    self.w.local_set(t);
                }
                self.w.local_get(root).i32_const(row.words);
                self.storage_call(span, "fill!", HeapOp::Overwrite);
                self.w.local_tee(root).local_set(target);
                self.fill_rows(&row, root, &temps);
                for (&t, lane) in temps.iter().zip(&row.lanes) {
                    if lane.managed {
                        self.release_local(t);
                    }
                }
            }
            Collection::Write => {
                let index = self.temp(I64);
                let ptr = self.temp(I32);
                self.expr(&args[1]);
                self.w.local_set(index);
                self.expr(&args[2]);
                for &t in temps.iter().rev() {
                    self.w.local_set(t);
                }
                self.w.local_get(root).local_get(index).i32_const(row.words);
                self.storage_call(span, "set!", HeapOp::PrepareWrite);
                self.w.local_set(self.status).local_set(root);
                self.w.local_get(self.status).if_(BlockType::Empty);
                for (&t, lane) in temps.iter().zip(&row.lanes) {
                    if lane.managed {
                        self.release_local(t);
                    }
                }
                self.w.else_();
                self.w
                    .local_get(root)
                    .local_get(index)
                    .i32_wrap_i64()
                    .i32_const(row.words * 8)
                    .i32_mul()
                    .i32_add()
                    .local_set(ptr);
                for &t in &temps {
                    self.w.local_get(t);
                }
                row.write(self, ptr, HEADER as u64, &temps, true);
                self.w
                    .local_get(root)
                    .local_set(target)
                    .end()
                    .local_get(self.status);
            }
            _ => unreachable!(),
        }
    }
}
