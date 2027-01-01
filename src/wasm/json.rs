//! JSON ABI. Copy returned text into Panda-owned storage before
//! another call can replace the host's pending text.
use super::{Body, HEADER, HeapOp, Host, I32, I64, storage, text::BYTES};
use crate::ir::{Expr, Kind, Target};
use crate::json::{Lane, Op};
use wasm_encoder::BlockType::Empty;

fn joined(e: &Expr) -> Option<&[Expr]> {
    let Kind::Try(call) = &e.kind else {
        return None;
    };
    match &call.kind {
        Kind::Call {
            target: Target::Json(Op::Concat),
            args,
            ..
        } => Some(args),
        _ => None,
    }
}

impl Body<'_> {
    /// A derived record is a balanced tree of fallible fragment joins.
    /// Preserve each size check and its position relative to other failures,
    /// but allocate and copy only once for a group of up to 16 fragments.
    pub(super) fn json_join(&mut self, e: &Expr) -> bool {
        if joined(e).is_none() {
            return false;
        }
        let saved = self.pending.len();
        let mut parts = Vec::new();
        let size = self.join_size(e, 4, &mut parts);
        let (out, dest) = (self.temp(I32), self.temp(I32));
        self.w
            .local_get(size)
            .i32_const(7)
            .i32_add()
            .i32_const(3)
            .i32_shr_u();
        self.storage_call(e.span, "json", HeapOp::Alloc);
        self.w
            .local_tee(out)
            .local_get(size)
            .i32_store(BYTES)
            .local_get(out)
            .i32_const(HEADER)
            .i32_add()
            .local_set(dest);
        for (handle, len) in parts {
            self.w
                .local_get(dest)
                .local_get(handle)
                .i32_const(HEADER)
                .i32_add()
                .local_get(len)
                .memory_copy(0, 0)
                .local_get(dest)
                .local_get(len)
                .i32_add()
                .local_set(dest);
        }
        while self.pending.len() > saved {
            let handle = self.pending.pop().unwrap();
            self.release_local(handle);
        }
        self.w.local_get(out);
        true
    }

    fn join_size(&mut self, e: &Expr, depth: u8, parts: &mut Vec<(u32, u32)>) -> u32 {
        let size = self.temp(I32);
        if depth > 0
            && let Some(args) = joined(e)
        {
            #[cfg(test)]
            crate::sdk_audit::mark(&mut self.w, e.span);
            let left = self.join_size(&args[0], depth - 1, parts);
            let right = self.join_size(&args[1], depth - 1, parts);
            // Both children are bounded by the 16 MiB wire limit.
            self.w
                .local_get(left)
                .local_get(right)
                .i32_add()
                .local_tee(size)
                .i32_const(crate::json::LIMIT as i32)
                .i32_gt_u()
                .if_(Empty)
                .i32_const(crate::json::ENCODE)
                .local_set(self.status);
            #[cfg(test)]
            crate::sdk_audit::outcome(&mut self.w, e.span, false);
            self.fail();
            self.w.end();
            #[cfg(test)]
            crate::sdk_audit::outcome(&mut self.w, e.span, true);
        } else {
            self.expr(e);
            let handle = self.temp(I32);
            self.w.local_tee(handle).i32_load(BYTES).local_set(size);
            // A later field can fail. Ordinary operand cleanup owns all
            // pending dynamic strings until the copy is complete.
            if !matches!(e.kind, Kind::Text(_) | Kind::Borrow(_)) {
                self.pending.push(handle);
            }
            parts.push((handle, size));
        }
        size
    }

    pub(super) fn json(&mut self, op: Op, span: crate::Span, borrowed_text: bool) {
        if op == Op::EncodeBool {
            self.w.if_(wasm_encoder::BlockType::Result(I32));
            self.text_literal("true");
            self.w.else_();
            self.text_literal("false");
            self.w.end().i32_const(0);
            return;
        }
        let id = self.host_index(Host::Json);
        let (lo, hi, status) = (self.temp(I64), self.temp(I64), self.temp(I32));
        let mut text = vec![];
        let mode = if op.preserves_input() {
            crate::json::KEEP_INPUT
        } else {
            0
        };
        self.w
            .i64_const(mode)
            .local_set(lo)
            .i64_const(0)
            .local_set(hi);
        for t in op.inputs().iter().rev() {
            match t {
                Lane::Text => {
                    let slot = self.temp(I32);
                    self.w.local_set(slot);
                    text.push(slot);
                }
                Lane::IntArray | Lane::TextArray => {
                    self.json_push_array(
                        id,
                        *t,
                        lo,
                        matches!(op, Op::EncodeItems | Op::EncodeEntries),
                    );
                }
                Lane::Index => {
                    self.w.local_set(hi);
                }
                Lane::Int | Lane::Float => {
                    self.w.local_set(lo);
                }
                Lane::Decimal => {
                    self.w.local_set(hi).local_set(lo);
                }
                Lane::DecodeError | Lane::EncodeError | Lane::Bool => {
                    self.w.i64_extend_i32_s().local_set(lo);
                }
                Lane::Unit => unreachable!(),
            }
        }
        self.w.i32_const(op as i32).local_get(lo).local_get(hi);
        for &s in text.iter().rev() {
            self.w
                .local_get(s)
                .i32_const(HEADER)
                .i32_add()
                .local_get(s)
                .i32_load(BYTES);
        }
        for _ in text.len()..2 {
            self.w.i32_const(0).i32_const(0);
        }
        self.w
            .call(id)
            .local_set(status)
            .local_set(hi)
            .local_set(lo);
        if op.preserves_input() {
            // Retain the operand's ownership on success. On failure the
            // inactive success value is null and owns no reference.
            let input = text[0];
            self.w
                .local_get(status)
                .i32_eqz()
                .if_(wasm_encoder::BlockType::Result(I32));
            self.w.local_get(input).else_();
            self.release_local(input);
            self.w.i32_const(0).end().local_get(status);
            return;
        }
        if !borrowed_text {
            for s in text {
                self.release_local(s);
            }
        }
        match op.output() {
            Lane::Unit => {}
            Lane::Int | Lane::Float | Lane::Index => {
                self.w.local_get(lo);
            }
            Lane::Decimal => {
                self.w.local_get(lo).local_get(hi);
            }
            Lane::Bool | Lane::DecodeError | Lane::EncodeError => {
                self.w.local_get(lo).i32_wrap_i64();
            }
            lane @ (Lane::Text | Lane::IntArray | Lane::TextArray) => {
                self.w
                    .local_get(status)
                    .i32_eqz()
                    .if_(wasm_encoder::BlockType::Result(I32));
                if lane == Lane::Text {
                    self.host_text(id, span, lo, "json", None);
                } else {
                    self.host_array(id, span, lane, lo, "json");
                }
                self.w.else_().i32_const(0).end();
            }
        }
        if op.failure().is_some() {
            self.w.local_get(status);
        }
    }

    fn host_text(
        &mut self,
        id: u32,
        span: crate::Span,
        lo: u32,
        site: &'static str,
        input_bytes: Option<u32>,
    ) {
        let (handle, size) = (self.temp(I32), self.temp(I32));
        self.w.local_get(lo);
        if let Some(bytes) = input_bytes {
            self.w.local_get(bytes).i64_extend_i32_u();
        } else {
            self.w.i64_const(crate::INPUT_LIMIT as i64);
        }
        self.w.i64_gt_u().if_(Empty).unreachable().end();
        // Round up in 64 bits. The allocator checks the word count and header.
        self.w
            .local_get(lo)
            .i64_const(7)
            .i64_add()
            .i64_const(3)
            .i64_shr_u()
            .i32_wrap_i64();
        self.storage_call(span, site, HeapOp::Alloc);
        self.w
            .local_tee(handle)
            .local_get(lo)
            .i32_wrap_i64()
            .local_tee(size)
            .i32_store(BYTES)
            .local_get(handle)
            .i32_const(HEADER)
            .i32_add()
            .local_get(size)
            .call(id + 1)
            .local_get(handle);
    }

    // Leave the address of slot i on the stack. The host only sees an
    // integer or an immutable UTF-8 slice, even for shared array values.
    fn json_slots(&mut self, root: u32, count: u32) -> u32 {
        let i = self.temp(I32);
        self.w
            .i32_const(0)
            .local_set(i)
            .block(Empty)
            .loop_(Empty)
            .local_get(i)
            .local_get(count)
            .i32_ge_u()
            .br_if(1)
            .local_get(root)
            .local_get(i)
            .i32_const(3)
            .i32_shl()
            .i32_add();
        i
    }

    fn json_end_slots(&mut self, i: u32) {
        self.w
            .local_get(i)
            .i32_const(1)
            .i32_add()
            .local_set(i)
            .br(0)
            .end()
            .end();
    }

    fn json_push_array(&mut self, id: u32, lane: Lane, lo: u32, raw: bool) {
        let (root, count) = (self.temp(I32), self.temp(I32));
        self.w
            .local_tee(root)
            .i32_load(storage::COUNT)
            .local_tee(count)
            .i64_extend_i32_u()
            .local_set(lo);
        let i = self.json_slots(root, count);
        if lane == Lane::TextArray {
            let s = self.temp(I32);
            self.w
                .i32_load(storage::field(HEADER as u64))
                .local_set(s)
                .i64_const(i64::from(raw))
                .local_get(s)
                .i32_const(HEADER)
                .i32_add()
                .local_get(s)
                .i32_load(BYTES);
        } else {
            self.w
                .i64_load(storage::field(HEADER as u64))
                .i32_const(0)
                .i32_const(-1);
        }
        self.w.call(id + 3);
        self.json_end_slots(i);
        self.release_local(root);
    }

    fn host_array(&mut self, id: u32, span: crate::Span, lane: Lane, lo: u32, site: &'static str) {
        let (root, count) = (self.temp(I32), self.temp(I32));
        self.w
            .local_get(lo)
            .i64_const(65535)
            .i64_gt_u()
            .if_(Empty)
            .unreachable()
            .end()
            .local_get(lo)
            .i32_wrap_i64()
            .local_tee(count);
        self.storage_call(span, site, HeapOp::Alloc);
        self.w
            .local_tee(root)
            .local_get(count)
            .i32_store(storage::COUNT);
        if lane == Lane::TextArray {
            self.w
                .local_get(root)
                .i32_const(8)
                .i32_store(storage::STRIDE);
        }
        let i = self.json_slots(root, count);
        self.w.call(id + 2);
        if lane == Lane::TextArray {
            self.w.local_set(lo);
            self.host_text(id, span, lo, site, None);
            self.w.i64_extend_i32_u();
        }
        self.w.i64_store(storage::field(HEADER as u64));
        self.json_end_slots(i);
        self.w.local_get(root);
    }
}

// Standard calls share the bounded UTF-8 and array transfer protocol, but
// import a named function for each capability. Scalar slots hold raw bits.
impl Body<'_> {
    pub(super) fn standard(&mut self, op: crate::standard::Op, span: crate::Span, id: u32) {
        use crate::standard::{Lane as Field, Op as Std};
        if op.uses_memory() {
            self.ensure_memory();
        }
        // Decimal returns two i64s and the error tag. Use a dedicated
        // string-to-pair import and preserve every existing standard ABI.
        if op == Std::ParseDecimal {
            let input = self.temp(I32);
            self.w
                .local_tee(input)
                .i32_const(HEADER)
                .i32_add()
                .local_get(input)
                .i32_load(BYTES)
                .call(id);
            self.release_local(input);
            return;
        }
        let c = op.contract();
        // These infallible operations cannot grow their first string input.
        // Save its byte count before the host call and the handle release.
        let input_bytes = matches!(
            op,
            Std::Trim
                | Std::TrimStart
                | Std::TrimEnd
                | Std::RemovePrefix
                | Std::RemoveSuffix
                | Std::Lower
                | Std::Upper
                | Std::PathName
                | Std::Parent
                | Std::Stem
                | Std::Extension
        )
        .then(|| self.temp(I32));
        let (lo, hi, status) = (self.temp(I64), self.temp(I64), self.temp(I32));
        let mut strings = Vec::new();
        self.w.i64_const(0).local_set(lo).i64_const(0).local_set(hi);
        for (i, (lane, _)) in c.inputs.iter().enumerate().rev() {
            match lane {
                Field::Text | Field::Bytes => {
                    let s = self.temp(if *lane == Field::Bytes { I64 } else { I32 });
                    self.w.local_set(s);
                    strings.push((s, *lane));
                }
                Field::Strings => self.json_push_array(id, Lane::TextArray, lo, false),
                Field::Int | Field::Float => {
                    self.w.local_set(if i == 0 { lo } else { hi });
                }
                Field::Decimal => {
                    self.w.local_set(hi).local_set(lo);
                }
                Field::Bool | Field::Unit => unreachable!(),
            }
        }
        self.w.local_get(lo).local_get(hi);
        for (i, &(s, lane)) in strings.iter().rev().enumerate() {
            if lane == Field::Bytes {
                self.byte_window(s);
                continue;
            }
            self.w
                .local_get(s)
                .i32_const(HEADER)
                .i32_add()
                .local_get(s)
                .i32_load(BYTES);
            if i == 0
                && let Some(bytes) = input_bytes
            {
                self.w.local_tee(bytes);
            }
        }
        for _ in strings.len()..3 {
            self.w.i32_const(0).i32_const(0);
        }
        self.w.call(id).local_set(status).local_set(lo);
        for (s, lane) in strings {
            if lane == Field::Text {
                self.release_local(s);
            }
        }
        match c.output {
            Field::Unit => {}
            Field::Int | Field::Float => {
                self.w.local_get(lo);
            }
            Field::Bool => {
                self.w.local_get(lo).i32_wrap_i64();
            }
            Field::Text | Field::Strings => {
                self.w
                    .local_get(status)
                    .i32_eqz()
                    .if_(wasm_encoder::BlockType::Result(I32));
                if c.output == Field::Text {
                    self.host_text(id, span, lo, c.name, input_bytes);
                } else {
                    self.host_array(id, span, Lane::TextArray, lo, c.name);
                }
                self.w.else_().i32_const(0).end();
            }
            Field::Decimal | Field::Bytes => unreachable!(),
        }
        if c.failure.is_some() {
            self.w.local_get(status);
        }
    }
}
