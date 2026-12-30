//! JSON ABI. Copy returned text into Panda-owned storage before
//! another call can replace the host's pending text.
use super::{Body, HEADER, HeapOp, Host, I32, I64, storage, text::BYTES};
use crate::json::{Lane, Op};
use wasm_encoder::BlockType::Empty;

impl Body<'_> {
    pub(super) fn json(&mut self, op: Op, span: crate::Span) {
        let id = self.host_index(Host::Json);
        let (lo, hi, status) = (self.temp(I64), self.temp(I64), self.temp(I32));
        let mut text = vec![];
        self.w.i64_const(0).local_set(lo).i64_const(0).local_set(hi);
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
        for s in text {
            self.release_local(s);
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
                    self.json_text(id, span, lo);
                } else {
                    self.json_array(id, span, lane, lo);
                }
                self.w.else_().i32_const(0).end();
            }
        }
        if op.failure().is_some() {
            self.w.local_get(status);
        }
    }

    fn json_text(&mut self, id: u32, span: crate::Span, lo: u32) {
        let (handle, size) = (self.temp(I32), self.temp(I32));
        self.w
            .local_get(lo)
            .i64_const(crate::INPUT_LIMIT as i64)
            .i64_gt_u()
            .if_(Empty)
            .unreachable()
            .end();
        self.w
            .local_get(lo)
            .i32_wrap_i64()
            .local_tee(size)
            .i32_const(7)
            .i32_add()
            .i32_const(3)
            .i32_shr_u();
        self.storage_call(span, "json", HeapOp::Alloc);
        self.w
            .local_tee(handle)
            .local_get(size)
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

    fn json_array(&mut self, id: u32, span: crate::Span, lane: Lane, lo: u32) {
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
        self.storage_call(span, "json", HeapOp::Alloc);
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
            self.json_text(id, span, lo);
            self.w.i64_extend_i32_u();
        }
        self.w.i64_store(storage::field(HEADER as u64));
        self.json_end_slots(i);
        self.w.local_get(root);
    }
}
