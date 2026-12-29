//! Scalar JSON ABI. Copy returned text into Panda-owned storage before
//! another call can replace the host's pending text.
use super::{Body, HEADER, HeapOp, Host, I32, I64, text::BYTES};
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
            Lane::Int | Lane::Float => {
                self.w.local_get(lo);
            }
            Lane::Decimal => {
                self.w.local_get(lo).local_get(hi);
            }
            Lane::Bool | Lane::DecodeError | Lane::EncodeError => {
                self.w.local_get(lo).i32_wrap_i64();
            }
            Lane::Text => {
                let (handle, size) = (self.temp(I32), self.temp(I32));
                self.w
                    .i32_const(0)
                    .local_set(handle)
                    .local_get(status)
                    .i32_eqz()
                    .if_(Empty);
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
                    .end()
                    .local_get(handle);
            }
        }
        if op.failure().is_some() {
            self.w.local_get(status);
        }
    }
}
