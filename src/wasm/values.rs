//! Every managed scalar on the evaluation stack owns one reference, unless
//! the checker explicitly marked the expression as a borrow. A consuming
//! operation transfers that reference. A discarded value releases it.

use super::{ARITHMETIC, Body, HEADER, HeapOp, I32, layout, storage};
use crate::Span;
use crate::ir::{Collection, Expr, Kind, Place, Target, Ty, Type};
use wasm_encoder::BlockType;

impl Body<'_> {
    pub(super) fn ensure_memory(&mut self) {
        if self.data.is_empty() {
            self.data.extend(storage::static_header(0));
        }
    }

    pub(super) fn heap(&mut self, op: HeapOp) {
        self.ensure_memory();
        self.w.call(self.storage.id(op));
    }

    pub(super) fn release_local(&mut self, slot: u32) {
        self.w.local_get(slot);
        self.heap(HeapOp::Release);
    }

    pub(super) fn cleanup(&mut self, failure: bool) {
        if failure {
            // Earlier operands may be waiting below a failed argument.
            for i in 0..self.pending.len() {
                self.release_local(self.pending[i]);
            }
        }
        for &place in self.drops {
            // A direct input still holds the caller's original reference
            // on failure. On success every mutable input is returned.
            if !self.mutable_params.contains(&place.slot)
                || (failure && !self.direct_params.contains(&place.slot))
            {
                self.release_local(self.range(place).start);
            }
        }
    }

    pub(super) fn discard(&mut self, ty: Type) {
        for scalar in self.program.scalars(&ty).iter().rev() {
            if scalar.managed() {
                self.heap(HeapOp::Release);
            } else {
                self.w.drop();
            }
        }
    }

    pub(super) fn load(&mut self, place: Place, mode: &Kind) {
        for (i, scalar) in self.range(place).zip(self.program.scalars(&place.ty)) {
            self.w.local_get(i);
            if scalar.managed() {
                match mode {
                    Kind::Move(_) => {
                        self.w.i32_const(0).local_set(i);
                    }
                    Kind::Borrow(_) => {}
                    _ => self.heap(HeapOp::Retain),
                }
            }
        }
    }

    pub(super) fn store(&mut self, place: Place) {
        for (i, scalar) in self.range(place).zip(self.program.scalars(&place.ty)).rev() {
            if scalar.managed() {
                self.release_local(i);
            }
            self.w.local_set(i);
        }
    }

    // Preserve just the operand references that a later try may need to
    // release. Scalars above a reference must be popped and pushed back.
    fn protect(&mut self, ty: Type) {
        let scalars = self.program.scalars(&ty);
        let Some(first) = scalars.iter().position(|s| s.managed()) else {
            return;
        };
        let mut restore = Vec::new();
        for (i, t) in layout(ty, self.program)
            .into_iter()
            .enumerate()
            .skip(first)
            .rev()
        {
            let slot = self.temp(t);
            if scalars[i].managed() {
                self.pending.push(slot);
            }
            if i == first {
                self.w.local_tee(slot);
            } else {
                self.w.local_set(slot);
                restore.push(slot);
            }
        }
        for i in restore.into_iter().rev() {
            self.w.local_get(i);
        }
    }

    pub(super) fn storage_call(&mut self, span: Span, operation: &'static str, helper: HeapOp) {
        self.ensure_memory();
        self.measure_call(span, operation, self.storage.id(helper));
    }

    fn measure_call(&mut self, span: Span, operation: &'static str, id: u32) {
        self.measure(span, operation, |w| {
            w.call(id);
        });
    }

    fn measure(
        &mut self,
        span: Span,
        operation: &'static str,
        emit: impl FnOnce(&mut wasm_encoder::InstructionSink),
    ) {
        if let Some(sites) = &mut self.sites {
            let index = sites.len();
            sites.push((span, operation));
            let entry = std::array::from_fn(|_| self.temp(super::I64));
            storage::measured(&mut self.w, index, emit, entry);
        } else {
            emit(&mut self.w);
        }
    }

    pub(super) fn call(&mut self, span: Span, target: Target, args: &[Expr], writes: &[Place]) {
        if let Target::Collection(op) = target {
            self.collection(span, op, args, writes);
            return;
        }
        if let Target::Json(op) = target
            && !op.preserves_input()
            && args.iter().all(|arg| {
                arg.ty == Ty::Value(Type::Text) && matches!(arg.kind, Kind::Get(_) | Kind::Text(_))
            })
        {
            // A host read is synchronous. Plain loads and literals cannot
            // fail, mutate, or move an earlier operand before that read.
            for arg in args {
                if let Kind::Get(place) = arg.kind {
                    self.load(place, &Kind::Borrow(place));
                } else {
                    self.expr(arg);
                }
            }
            self.json(op, span, true);
            return;
        }
        match target {
            Target::Variant { layout, start, .. } => {
                for field in &self.program.records[layout].fields[..start] {
                    self.inactive(field.ty);
                }
            }
            Target::Failure(success) => self.inactive(success),
            _ => {}
        }
        let callee = match target {
            Target::Function(i) => Some(&self.program.functions[i]),
            _ => None,
        };
        let saved = self.pending.len();
        let mut snapshots = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            if let Some(p) = callee.and_then(|f| f.shared_place(args, index)) {
                self.load(p, &Kind::Borrow(p));
                continue;
            }
            if callee.is_some_and(|f| f.direct_params.contains(&index)) {
                let Kind::Get(p) = arg.kind else {
                    unreachable!("verified mutable value")
                };
                // The caller keeps ownership until *all* arguments have
                // succeeded. A later argument can still exit early.
                self.load(p, &Kind::Borrow(p));
                continue;
            }
            self.expr(arg);
            let shared = callee.is_some_and(|f| f.shared_params.contains(&index));
            if (shared || index + 1 < args.len())
                && !matches!(arg.kind, Kind::Borrow(_))
                && let Ty::Value(ty) = arg.ty
            {
                let start = self.pending.len();
                self.protect(ty);
                if shared {
                    // The original value may change in a later operand.
                    // Own this snapshot through the call. Early exits use
                    // the ordinary pending-operand cleanup instead.
                    snapshots.extend_from_slice(&self.pending[start..]);
                }
            }
        }
        self.pending.truncate(saved);
        let conditional = match target {
            Target::Assert => {
                if let Some(id) = self.storage.test_assert {
                    self.w
                        .i64_const(span.start as i64)
                        .i64_const(span.end as i64)
                        .call(id);
                } else {
                    // No test host, counters or source offsets in production.
                    self.w.i32_eqz().if_(BlockType::Empty).unreachable().end();
                }
                return;
            }
            Target::Constructor | Target::Failure(_) | Target::Retype => return,
            Target::Proven { op, .. } => {
                use crate::ast::Op;
                match op {
                    Op::Add => self.w.i64_add(),
                    Op::Sub => self.w.i64_sub(),
                    Op::Mul => self.w.i64_mul(),
                    _ => unreachable!(),
                };
                return;
            }
            Target::Require => {
                // Both arguments have run. Convert the 0/1 Option tag into
                // success or the exact user-supplied failure tag.
                self.w.i32_mul();
                return;
            }
            Target::Success => {
                self.w.i32_const(0);
                return;
            }
            Target::Variant { layout, start, tag } => {
                let fields = &self.program.records[layout].fields;
                for field in &fields[start + args.len()..fields.len() - 1] {
                    self.inactive(field.ty);
                }
                self.w.i32_const(tag);
                return;
            }
            Target::Numeric(op) => {
                self.numeric(op);
                return;
            }
            Target::Json(op) => {
                self.json(op, span, false);
                return;
            }
            Target::Host(host) => {
                self.host_call(host, span);
                return;
            }
            Target::TextCompare { exact } => {
                self.compare_text(exact);
                return;
            }
            Target::Function(i) => {
                let id = self.storage.imports + ARITHMETIC.len() as u32 + i as u32;
                if let Some(&op) = self.program.library.get(&i) {
                    self.measure_call(span, op, id);
                } else {
                    self.w.call(id);
                }
                !writes.is_empty() && self.program.functions[i].fails
            }
            Target::Collection(_) => unreachable!(),
        };
        for slot in snapshots {
            self.release_local(slot);
        }
        if conditional {
            self.w.local_set(self.status);
        }
        for (ordinal, &place) in writes.iter().enumerate().rev() {
            let direct =
                callee.is_some_and(|f| f.direct_params.contains(&f.mutable_params[ordinal]));
            for (i, scalar) in self.range(place).zip(self.program.scalars(&place.ty)).rev() {
                if scalar.managed() && !scalar.exclusive() && !direct {
                    if conditional {
                        self.w
                            .local_get(self.status)
                            .i32_eqz()
                            .if_(BlockType::Empty);
                    }
                    self.release_local(i);
                    if conditional {
                        self.w.end();
                    }
                }
                if conditional {
                    // The old input belongs to the caller until success.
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

    fn collection(&mut self, span: Span, op: Collection, args: &[Expr], writes: &[Place]) {
        self.ensure_memory();
        if let Collection::Allocate { ty, checked } = op {
            self.allocate_collection(span, ty, checked, args);
            return;
        }
        if let Collection::Elements(item) = op {
            self.elements(span, item, args);
            return;
        }
        if op == Collection::Length
            && let Some(text) = args[0].word_source()
        {
            self.expr(text);
            let source = self.temp(I32);
            self.w.local_tee(source).i32_const(0);
            self.storage_call(args[0].span, "words", HeapOp::Split);
            self.w.i64_extend_i32_u();
            self.release_local(source);
            return;
        }
        if op == Collection::PopOwned {
            let root = self.range(writes[0]).start;
            let count = self.temp(I32);
            let last = self.temp(I32);
            let storage = self.storage;
            self.measure(span, "pop!", |w| storage.pop_owned(w, root, count, last));
            return;
        }
        if op == Collection::TrimLast {
            let root = self.range(writes[0]).start;
            let count = self.temp(super::I64);
            self.expr(&args[1]);
            self.w
                .local_set(count)
                .local_get(root)
                .i32_const(super::iteration_stride(args[0].ty, self.program) / 8)
                .local_get(count);
            self.heap(HeapOp::TrimArray);
            self.w.local_set(root);
            return;
        }
        if op == Collection::Append {
            let Ty::Value(element) = args[1].ty else {
                unreachable!()
            };
            self.append(span, args, writes[0], element);
            return;
        }
        if matches!(op, Collection::Read | Collection::Write | Collection::Fill)
            && let Ty::Value(t) = args[0].ty
            && let Some(item) = t.row_element(&self.program.elements)
            && item != Type::Int
        {
            self.row_operation(span, op, args, writes, item);
            return;
        }
        let view = matches!(args[0].ty,Ty::Value(t) if t.view());
        let bytes = matches!(args[0].ty,Ty::Value(t) if t.byte_storage()||t==Type::Text);
        let length = storage::COUNT;
        let read = if bytes {
            HeapOp::ReadByte
        } else {
            HeapOp::Read
        };
        self.expr(&args[0]);
        match op {
            Collection::Append
            | Collection::PopOwned
            | Collection::TrimLast
            | Collection::Elements(_) => unreachable!(),
            Collection::KeyEqual | Collection::KeyHash => {
                let text = matches!(
                    args[0].ty,
                    Ty::Value(Type::Text | Type::Domain { text: true, .. })
                );
                let wide = matches!(
                    args[0].ty,
                    Ty::Value(Type::Int | Type::Domain { text: false, .. })
                );
                if op == Collection::KeyEqual {
                    self.expr(&args[1]);
                    if text {
                        self.compare_text(true);
                    } else if wide {
                        self.w.i64_eq();
                    } else {
                        self.w.i32_eq();
                    }
                } else if text {
                    self.heap(HeapOp::HashText);
                } else {
                    if !wide {
                        self.w.i64_extend_i32_s();
                    }
                    let bits = self.temp(super::I64);
                    for (shift, multiplier) in crate::ir::KEY_STAGES {
                        self.w
                            .local_tee(bits)
                            .local_get(bits)
                            .i64_const(i64::from(shift))
                            .i64_shr_u()
                            .i64_xor();
                        if multiplier != 1 {
                            self.w.i64_const(multiplier as i64).i64_mul();
                        }
                    }
                    self.w.i32_wrap_i64().i64_extend_i32_u();
                }
            }
            Collection::Words => self.storage_call(span, "words", HeapOp::Words),
            Collection::Count => {
                self.w
                    .i32_const(i32::from(args[0].ty == Ty::Value(Type::Graphemes)));
                self.heap(HeapOp::CountSegments);
            }
            Collection::View | Collection::Slice => {
                if !view {
                    let owner = self.temp(I32);
                    self.w
                        .local_tee(owner)
                        .i32_load(length)
                        .i64_extend_i32_u()
                        .i64_const(32)
                        .i64_shl();
                    self.w
                        .local_get(owner)
                        .i32_const(HEADER)
                        .i32_add()
                        .i64_extend_i32_u()
                        .i64_or();
                }
                if op == Collection::Slice {
                    self.expr(&args[1]);
                    self.expr(&args[2]);
                    self.w
                        .i32_const(super::iteration_stride(args[0].ty, self.program));
                    self.heap(HeapOp::Slice);
                }
            }
            Collection::Freeze => {}
            Collection::Thaw => {
                self.w
                    .i32_const(super::iteration_stride(args[0].ty, self.program) / 8);
                self.storage_call(span, "thaw", HeapOp::Unique);
            }
            Collection::Allocate { .. } => unreachable!(),
            Collection::Length if view => {
                self.w.i64_const(32).i64_shr_u();
            }
            Collection::Read if view => {
                let view = self.temp(super::I64);
                self.w
                    .local_tee(view)
                    .i32_wrap_i64()
                    .local_get(view)
                    .i64_const(32)
                    .i64_shr_u()
                    .i32_wrap_i64();
                self.expr(&args[1]);
                self.heap(read);
            }
            Collection::Read | Collection::Length => {
                let root = self.temp(I32);
                self.w.local_set(root);
                let owned = !matches!(args[0].kind, Kind::Borrow(_));
                if owned {
                    self.pending.push(root);
                }
                if op == Collection::Read {
                    self.w.local_get(root).i32_const(HEADER).i32_add();
                    self.w.local_get(root).i32_load(length);
                    self.expr(&args[1]);
                    self.heap(read);
                } else {
                    self.w.local_get(root).i32_load(length).i64_extend_i32_u();
                }
                if owned {
                    self.pending.pop();
                    self.release_local(root);
                }
            }
            Collection::Write | Collection::Fill => {
                for arg in &args[1..] {
                    self.expr(arg);
                }
                let dst = self.range(writes[0]).start;
                if op == Collection::Write {
                    self.storage_call(
                        span,
                        "set!",
                        if bytes {
                            HeapOp::WriteByte
                        } else {
                            HeapOp::Write
                        },
                    );
                    self.w
                        .local_set(self.status)
                        .local_set(dst)
                        .local_get(self.status);
                } else {
                    let value = self.temp(super::I64);
                    self.w.local_set(value).i32_const(1);
                    self.storage_call(span, "fill!", HeapOp::Overwrite);
                    self.w.local_get(value);
                    self.heap(HeapOp::Fill);
                    self.w.local_set(dst);
                }
            }
        }
    }
}
