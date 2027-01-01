//! String handles share the storage allocator. The block size counts words
//! for free-list reuse. The last header word counts actual UTF-8 bytes.
//! Strings are immutable, never NUL-terminated, and never normalized.
use super::{Body, HEADER, HeapOp, Host, I32, storage};
use wasm_encoder::{BlockType::Empty, MemArg};

pub(super) const BYTES: MemArg = storage::field(12);

impl Body<'_> {
    pub(super) fn byte_window(&mut self, view: u32) {
        self.w
            .local_get(view)
            .i32_wrap_i64()
            .local_get(view)
            .i64_const(32)
            .i64_shr_u()
            .i32_wrap_i64();
    }

    pub(super) fn text_literal(&mut self, text: &str) {
        self.ensure_memory();
        let words = text.len().div_ceil(8);
        let mut header = storage::static_header(words);
        header[12..].copy_from_slice(&(text.len() as u32).to_le_bytes());
        self.w.i32_const(self.data.len() as i32);
        self.data.extend(header);
        self.data.extend(text.as_bytes());
        self.data.resize(self.data.len().next_multiple_of(8), 0);
    }

    pub(super) fn compare_text(&mut self, exact: bool) {
        let (left, right) = (self.temp(I32), self.temp(I32));
        self.w
            .local_set(right)
            .local_tee(left)
            .local_get(right)
            .i32_const(i32::from(exact));
        *self.search |= !exact;
        self.heap(HeapOp::CompareText);
        self.release_local(left);
        self.release_local(right);
    }

    pub(super) fn host_call(&mut self, host: Host, span: crate::Span) {
        let id = self.host_index(host);
        match host {
            Host::Standard(op) => self.standard(op, span, id),
            Host::Json => unreachable!("JSON uses a typed call"),
            Host::PrintInt
            | Host::PrintFloat
            | Host::PrintDecimal
            | Host::DecimalArithmetic
            | Host::DecimalCompare
            | Host::FloatToDecimal
            | Host::DecimalToInt
            | Host::DecimalToFloat => {
                self.w.call(id);
            }
            Host::ReadStdin => {
                self.read_input(id, span, crate::records::INPUT_TAG, "read_stdin", false)
            }
            Host::ReadLine => self.read_input(
                id,
                span,
                crate::records::INPUT_TAG,
                "std.io.read_line",
                true,
            ),
            Host::CreateFile => {
                let view = self.temp(super::I64);
                let path = self.temp(I32);
                self.w
                    .local_set(view)
                    .local_tee(path)
                    .i32_const(HEADER)
                    .i32_add()
                    .local_get(path)
                    .i32_load(BYTES);
                self.byte_window(view);
                self.w
                    .call(id)
                    .if_(wasm_encoder::BlockType::Result(I32))
                    .i32_const(crate::records::FILE_TAG)
                    .else_()
                    .i32_const(0)
                    .end();
                self.release_local(path);
            }
            Host::ReadFile | Host::ReadFileBytes | Host::NetworkRequest => {
                let text = self.temp(I32);
                self.w.local_tee(text).i32_const(HEADER).i32_add();
                self.w.local_get(text).i32_load(BYTES);
                let (tag, operation) = match host {
                    Host::ReadFile => (crate::records::FILE_TAG, "std.fs.read"),
                    Host::ReadFileBytes => (crate::records::FILE_TAG, "std.fs.read_bytes"),
                    _ => (crate::records::NETWORK_TAG, "std.net.request"),
                };
                self.read_input(id, span, tag, operation, false);
                self.release_local(text);
            }
            Host::PrintText => {
                let text = self.temp(I32);
                self.w.local_tee(text).i32_const(HEADER).i32_add();
                self.w.local_get(text).i32_load(BYTES).call(id);
                self.release_local(text);
            }
        }
    }

    // Text and owned byte buffers share a packed payload and byte length.
    // The host validates text before reporting the size, then retains the
    // bytes until the copy and cannot grow the module's heap itself.
    fn read_input(
        &mut self,
        id: u32,
        span: crate::Span,
        tag: i32,
        operation: &'static str,
        optional: bool,
    ) {
        let size = self.temp(I32);
        let handle = self.temp(I32);
        self.w
            .call(id)
            .local_tee(size)
            .i32_const(crate::INPUT_LIMIT as i32)
            .i32_gt_u()
            .if_(Empty);
        // A negative status (read or encoding error) also exceeds the
        // unsigned cap. Clear the handle if its scratch register was reused.
        self.w.i32_const(0).local_set(handle);
        if optional {
            // The line reader reserves -2 for normal end of input.
            self.w
                .i32_const(0)
                .i32_const(tag)
                .local_get(size)
                .i32_const(-2)
                .i32_eq()
                .select();
        } else {
            self.w.i32_const(tag);
        }
        self.w.local_set(self.status);
        self.w.else_();
        self.w
            .local_get(size)
            .i32_const(7)
            .i32_add()
            .i32_const(3)
            .i32_shr_u();
        self.storage_call(span, operation, HeapOp::Alloc);
        self.w.local_tee(handle).local_get(size).i32_store(BYTES);
        self.w
            .local_get(handle)
            .i32_const(HEADER)
            .i32_add()
            .local_get(size)
            .call(id + 1);
        self.w.i32_const(0).local_set(self.status).end();
        self.w.local_get(handle);
        if optional {
            self.w.local_get(size).i32_const(-2).i32_eq();
        }
        self.w.local_get(self.status);
    }
}
