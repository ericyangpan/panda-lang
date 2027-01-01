//! Private collection operations. A handle addresses a 16-byte header followed
//! by packed i64 values. Free lists group blocks by physical size. Address
//! zero is a permanent null handle, separate from the free-list heads.

pub(super) mod segments;
use wasm_encoder::{
    BlockType::Empty,
    CodeSection, ConstExpr, ExportKind, ExportSection, Function, FunctionSection, GlobalSection,
    GlobalType, InstructionSink, MemArg, MemArgTarget, TypeSection,
    ValType::{self, I32, I64},
};

pub(super) const HEADER: i32 = 16;
pub(super) const MAX_WORDS: u32 = (u32::MAX - HEADER as u32) / 8;
const END: u32 = 0;
const BUCKET_BITS: u32 = 8;
pub(super) const POOL_BYTES: usize = 4 << BUCKET_BITS;
const LEN: MemArg = field(0);
const REFS: MemArg = field(4);
const NEXT: MemArg = field(8);
// A live block uses the free-list link as the stride between owned handles.
// The count tracks only initialized elements during partial construction.
pub(super) const STRIDE: MemArg = field(8);
pub(super) const COUNT: MemArg = field(12);
pub(super) const ELEMENT: MemArg = field(0);

pub(super) const fn field(offset: u64) -> MemArg {
    MemArg {
        offset,
        align: 2,
        target: MemArgTarget::Memory(0),
        ordering: None,
    }
}

pub(super) fn static_header(len: usize) -> [u8; HEADER as usize] {
    let mut bytes = [0; HEADER as usize];
    bytes[..4].copy_from_slice(&(len as u32).to_le_bytes());
    bytes[4..8].copy_from_slice(&(-1i32).to_le_bytes());
    bytes[12..].copy_from_slice(&(len as u32).to_le_bytes());
    bytes
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub(super) enum Op {
    Alloc,
    Retain,
    Release,
    Unique,
    Fill,
    New,
    Read,
    Write,
    Slice,
    CompareText,
    Children,
    HashText,
    NewBytes,
    ReadByte,
    WriteByte,
    Overwrite,
    PrepareWrite,
    GrowArray,
    TrimArray,
    Decode,
    NextSegment,
    CountSegments,
    CopyText,
    NextWord,
    Split,
    Words,
    Category,
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum Counter {
    Allocations = 1,
    PoolHits,
    LiveBlocks,
    LiveBytes,
    PeakBytes,
    CopiedBytes,
    Retains,
    Releases,
    InPlace,
    HeapBytes,
}
use Counter::*;

const TRACED: [Counter; 5] = [Allocations, PoolHits, CopiedBytes, InPlace, HeapBytes];

pub(crate) fn site_counters() -> impl Iterator<Item = &'static str> {
    std::iter::once("executions").chain(TRACED.map(|c| COUNTERS[c as usize - 1]))
}

// The entry value is the work still unassigned to a source site. A
// callback (for example Ordered.before?) may charge its own allocations
// during a library call. Its charges must stay out of the caller's delta.
// Each invocation keeps its entry values in its own Wasm stack frame.
pub(super) fn measured(
    w: &mut InstructionSink,
    index: usize,
    emit: impl FnOnce(&mut InstructionSink),
    entry: [u32; TRACED.len()],
) {
    let charged = (1 + COUNTERS.len()) as u32;
    let base = charged + (TRACED.len() + index * (TRACED.len() + 1)) as u32;
    w.global_get(base).i64_const(1).i64_add().global_set(base);
    for (i, counter) in TRACED.into_iter().enumerate() {
        w.global_get(counter as u32)
            .global_get(charged + i as u32)
            .i64_sub()
            .local_set(entry[i]);
    }
    emit(w);
    for (i, counter) in TRACED.into_iter().enumerate() {
        let slot = base + 1 + i as u32;
        let total = charged + i as u32;
        w.global_get(slot)
            .global_get(counter as u32)
            .local_get(entry[i])
            .i64_sub()
            .local_tee(entry[i])
            .global_get(total)
            .i64_sub()
            .i64_add()
            .global_set(slot);
        w.local_get(entry[i]).global_set(total);
    }
}

pub(crate) const COUNTERS: &[&str] = &[
    "allocations",
    "poolHits",
    "liveBlocks",
    "liveBytes",
    "peakLiveBytes",
    "copiedBytes",
    "retains",
    "releases",
    "inPlaceWrites",
    "heapBytes",
];

#[derive(Clone, Copy)]
pub(super) struct Storage {
    pub unicode: Option<segments::Layout>,
    pub base: u32,
    pub imports: u32,
    pub test_assert: Option<u32>,
    pub profile: bool,
}

impl Storage {
    pub fn id(self, op: Op) -> u32 {
        self.base + op as u32
    }

    pub fn globals(self, end: usize, exports: &mut ExportSection, sites: usize) -> GlobalSection {
        let mut section = GlobalSection::new();
        let mutable = |val_type| GlobalType {
            val_type,
            mutable: true,
            shared: false,
        };
        section.global(mutable(I32), &ConstExpr::i32_const(end as i32));
        #[cfg(test)]
        crate::sdk_audit::globals(&mut section, exports, mutable(I32));
        if self.profile {
            for &name in COUNTERS {
                exports.export(name, ExportKind::Global, section.len());
                section.global(mutable(I64), &ConstExpr::i64_const(0));
            }
            if sites > 0 {
                for _ in TRACED {
                    section.global(mutable(I64), &ConstExpr::i64_const(0));
                }
            }
            for index in 0..sites {
                for name in site_counters() {
                    exports.export(
                        &format!("site{index}.{name}"),
                        ExportKind::Global,
                        section.len(),
                    );
                    section.global(mutable(I64), &ConstExpr::i64_const(0));
                }
            }
        }
        section
    }

    pub fn functions(
        self,
        types: &mut TypeSection,
        funcs: &mut FunctionSection,
        code: &mut CodeSection,
        pool: usize,
        search: bool,
    ) {
        let mut add = |op, params: &[ValType], results: &[ValType], body: Function| {
            debug_assert_eq!(funcs.len() + self.imports, self.id(op));
            funcs.function(types.len());
            types
                .ty()
                .function(params.iter().copied(), results.iter().copied());
            code.function(&body);
        };
        add(Op::Alloc, &[I32], &[I32], self.alloc(pool));
        add(Op::Retain, &[I32], &[I32], self.retain());
        add(Op::Release, &[I32], &[], self.release(pool));
        add(Op::Unique, &[I32, I32], &[I32], self.unique(Op::Unique));
        add(Op::Fill, &[I32, I64], &[I32], self.fill());
        add(Op::New, &[I64, I64], &[I32], self.new_array());
        add(Op::Read, &[I32, I32, I64], &[I64, I32], self.read());
        add(Op::Write, &[I32, I64, I64], &[I32, I32], self.write());
        add(Op::Slice, &[I64, I64, I64, I32], &[I64, I32], self.slice());
        add(
            Op::CompareText,
            &[I32, I32, I32],
            &[I32],
            super::search::compare(search),
        );
        add(Op::Children, &[I32, I32, I32], &[], self.children());
        add(Op::HashText, &[I32], &[I64], self.hash_text());
        add(Op::NewBytes, &[I64, I64], &[I32], self.new_bytes());
        add(
            Op::ReadByte,
            &[I32, I32, I64],
            &[I64, I32],
            self.read_byte(),
        );
        add(
            Op::WriteByte,
            &[I32, I64, I64],
            &[I32, I32],
            self.write_byte(),
        );
        add(
            Op::Overwrite,
            &[I32, I32],
            &[I32],
            self.unique(Op::Overwrite),
        );
        add(
            Op::PrepareWrite,
            &[I32, I64, I32],
            &[I32, I32],
            self.prepare_write(),
        );
        add(Op::GrowArray, &[I32, I32, I64], &[I32], self.grow_array());
        add(
            Op::TrimArray,
            &[I32, I32, I64],
            &[I32],
            self.unique(Op::TrimArray),
        );
        if let Some(layout) = self.unicode {
            add(Op::Decode, &[I32], &[I32, I32], segments::decode());
            add(
                Op::NextSegment,
                &[I32, I32, I32],
                &[I32],
                self.next_segment(layout.graphemes),
            );
            add(
                Op::CountSegments,
                &[I64, I32],
                &[I64],
                self.count_segments(),
            );
            add(Op::CopyText, &[I32, I32], &[I32], self.copy_text());
            add(
                Op::NextWord,
                &[I32, I32],
                &[I32, I32, I32],
                self.next_word(layout),
            );
            add(Op::Split, &[I32, I32], &[I32], self.split());
            add(Op::Words, &[I32], &[I32], self.words());
            if let Some(g) = layout.graphemes {
                add(Op::Category, &[I32], &[I32], segments::category(g));
            }
        }
    }

    // An exclusive row holds one handle. Shorten the live prefix without
    // releasing that handle. Return the handle and its Option tag.
    pub(super) fn pop_owned(self, w: &mut InstructionSink, root: u32, count: u32, last: u32) {
        w.local_get(root)
            .i32_load(COUNT)
            .local_tee(count)
            .if_(wasm_encoder::BlockType::Result(I32));
        self.count(w, InPlace, 1);
        w.local_get(root)
            .local_get(count)
            .i32_const(1)
            .i32_sub()
            .local_tee(last)
            .i32_store(COUNT)
            .local_get(root)
            .local_get(last)
            .i32_const(8)
            .i32_mul()
            .i32_add()
            .i32_load(field(HEADER as u64))
            .else_()
            .i32_const(0)
            .end()
            .local_get(count)
            .i32_eqz();
    }

    fn count(self, w: &mut InstructionSink, counter: Counter, delta: i64) {
        if self.profile {
            w.global_get(counter as u32)
                .i64_const(delta)
                .i64_add()
                .global_set(counter as u32);
        }
    }

    fn bytes(self, w: &mut InstructionSink, counter: Counter, len: u32, scale: i64) {
        if self.profile {
            w.global_get(counter as u32)
                .local_get(len)
                .i64_extend_i32_u()
                .i64_const(scale)
                .i64_mul()
                .i64_add()
                .global_set(counter as u32);
        }
    }

    // Input: a physical size in words. Output: a sentinel whose NEXT field
    // refers to a zero-initialized list head just beyond the static data.
    // Multiplicative hashing spreads powers of two across the table. Every
    // candidate still has to match the exact physical size.
    fn bucket(w: &mut InstructionSink, pool: usize) {
        w.i32_const(0x9e37_79b9u32 as i32)
            .i32_mul()
            .i32_const(32 - BUCKET_BITS as i32)
            .i32_shr_u()
            .i32_const(4)
            .i32_mul()
            .i32_const(pool as i32 - NEXT.offset as i32)
            .i32_add();
    }

    // Local 0 is the requested word count. Local 1 walks a free list,
    // 2 is its predecessor, 3 the new heap end and 4 the required page delta.
    fn alloc(self, pool: usize) -> Function {
        let mut f = Function::new([(4, I32)]);
        let mut w = f.instructions();
        // Reject both multiplication and header overflow before the request.
        w.local_get(0)
            .i32_const(MAX_WORDS as i32)
            .i32_gt_u()
            .if_(Empty)
            .unreachable()
            .end();
        // Keep small blocks exact. From 513 bytes through 1 MiB use eight
        // sizes per doubling. Larger requests keep exact sizes to avoid
        // rounding a valid large allocation past the worker memory limit.
        // shift = floor(log2(words - 1)) - 3. Round up to 1 << shift.
        w.local_get(0)
            .i32_const(65)
            .i32_sub()
            .i32_const((1 << 17) - 65)
            .i32_le_u()
            .if_(Empty)
            .i32_const(28)
            .local_get(0)
            .i32_const(1)
            .i32_sub()
            .local_tee(1)
            .i32_clz()
            .i32_sub()
            .local_set(2)
            .local_get(1)
            .local_get(2)
            .i32_shr_u()
            .i32_const(1)
            .i32_add()
            .local_get(2)
            .i32_shl()
            .local_set(0)
            .end();
        w.local_get(0);
        Self::bucket(&mut w, pool);
        w.local_set(2);
        w.block(Empty).block(Empty).loop_(Empty);
        w.local_get(2)
            .i32_load(NEXT)
            .local_tee(1)
            .i32_eqz()
            .br_if(1);
        w.local_get(1)
            .i32_load(LEN)
            .local_get(0)
            .i32_eq()
            .if_(Empty);
        w.local_get(2).local_get(1).i32_load(NEXT).i32_store(NEXT);
        self.count(&mut w, PoolHits, 1);
        w.br(3).end();
        w.local_get(1).local_set(2).br(0).end().end();

        // Lengths are bounded by the checker. Reject address wrap before
        // growing memory, and trap on host exhaustion before any data write.
        w.global_get(END)
            .local_tee(1)
            .local_get(0)
            .i32_const(8)
            .i32_mul()
            .i32_add()
            .i32_const(HEADER)
            .i32_add()
            .local_tee(3);
        w.local_get(1).i32_le_u().if_(Empty).unreachable().end();
        w.local_get(3)
            .i32_const(1)
            .i32_sub()
            .i32_const(16)
            .i32_shr_u()
            .i32_const(1)
            .i32_add()
            .memory_size(0)
            .i32_sub()
            .local_tee(4)
            .i32_const(0)
            .i32_gt_s()
            .if_(Empty);
        w.local_get(4)
            .memory_grow(0)
            .i32_const(-1)
            .i32_eq()
            .if_(Empty)
            .unreachable()
            .end()
            .end();
        w.local_get(3).global_set(END);
        self.count(&mut w, Allocations, 1);
        // END only advances on fresh allocations. Include header and rounded
        // capacity, including blocks that have since returned to the pool.
        self.count(&mut w, HeapBytes, i64::from(HEADER));
        self.bytes(&mut w, HeapBytes, 0, 8);
        w.end();
        self.count(&mut w, LiveBlocks, 1);
        self.bytes(&mut w, LiveBytes, 0, 8);
        if self.profile {
            w.global_get(LiveBytes as u32)
                .global_get(PeakBytes as u32)
                .i64_gt_u()
                .if_(Empty)
                .global_get(LiveBytes as u32)
                .global_set(PeakBytes as u32)
                .end();
        }
        w.local_get(1).local_get(0).i32_store(LEN);
        w.local_get(1).i32_const(1).i32_store(REFS);
        w.local_get(1).i32_const(0).i32_store(STRIDE);
        w.local_get(1).i32_const(0).i32_store(COUNT);
        w.local_get(1).end();
        f
    }

    // Visit initialized rows starting at the third argument.
    // The low 16 bits give the row stride. The high 16 bits encode
    // the number of *additional* handles in the prefix of each row.
    fn children(self) -> Function {
        let mut f = Function::new([(5, I32)]);
        let mut w = f.instructions();
        let (stride, count, item, end, ptr) = (3, 4, 5, 6, 7);
        w.local_get(0)
            .i32_load(STRIDE)
            .local_tee(stride)
            .i32_eqz()
            .if_(Empty)
            .return_()
            .end();
        w.local_get(stride)
            .i32_const(16)
            .i32_shr_u()
            .i32_const(8)
            .i32_mul()
            .i32_const(8)
            .i32_add()
            .local_set(end);
        w.local_get(stride)
            .i32_const(65535)
            .i32_and()
            .local_set(stride);
        w.local_get(0)
            .i32_load(COUNT)
            .local_get(2)
            .i32_sub()
            .local_set(count);
        w.local_get(0)
            .local_get(2)
            .local_get(stride)
            .i32_mul()
            .i32_add()
            .local_set(0);
        w.block(Empty).loop_(Empty);
        w.local_get(count).i32_eqz().br_if(1);
        w.i32_const(0).local_set(ptr).loop_(Empty);
        w.local_get(0)
            .local_get(ptr)
            .i32_add()
            .i32_load(field(HEADER as u64))
            .local_set(item);
        w.local_get(1).if_(Empty);
        w.local_get(item).call(self.id(Op::Retain)).drop();
        w.else_().local_get(item).call(self.id(Op::Release)).end();
        w.local_get(ptr)
            .i32_const(8)
            .i32_add()
            .local_tee(ptr)
            .local_get(end)
            .i32_lt_u()
            .br_if(0)
            .end();
        w.local_get(0).local_get(stride).i32_add().local_set(0);
        w.local_get(count)
            .i32_const(1)
            .i32_sub()
            .local_set(count)
            .br(0);
        w.end().end().end();
        f
    }

    fn prepare_write(self) -> Function {
        let mut f = Function::new([]);
        let mut w = f.instructions();
        w.local_get(1)
            .local_get(0)
            .i32_load(COUNT)
            .i64_extend_i32_u()
            .i64_ge_u()
            .if_(Empty)
            .local_get(0)
            .i32_const(crate::records::BOUNDS_TAG)
            .return_()
            .end();
        w.local_get(0)
            .local_get(2)
            .call(self.id(Op::Unique))
            .i32_const(0)
            .end();
        f
    }

    fn retain(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        w.local_get(0)
            .i32_load(REFS)
            .local_tee(1)
            .i32_const(-1)
            .i32_ne()
            .if_(Empty);
        w.local_get(1)
            .i32_const(1)
            .i32_lt_s()
            .if_(Empty)
            .unreachable()
            .end();
        self.count(&mut w, Retains, 1);
        w.local_get(0)
            .local_get(1)
            .i32_const(1)
            .i32_add()
            .i32_store(REFS);
        w.end().local_get(0).end();
        f
    }

    fn release(self, pool: usize) -> Function {
        let mut f = Function::new([(2, I32)]);
        let mut w = f.instructions();
        w.local_get(0)
            .i32_load(REFS)
            .local_tee(1)
            .i32_const(-1)
            .i32_eq()
            .if_(Empty)
            .return_()
            .end();
        w.local_get(1)
            .i32_const(1)
            .i32_lt_s()
            .if_(Empty)
            .unreachable()
            .end();
        self.count(&mut w, Releases, 1);
        w.local_get(0)
            .local_get(1)
            .i32_const(1)
            .i32_sub()
            .local_tee(1)
            .i32_store(REFS);
        w.local_get(1).i32_eqz().if_(Empty);
        w.local_get(0)
            .i32_const(0)
            .i32_const(0)
            .call(self.id(Op::Children));
        self.count(&mut w, LiveBlocks, -1);
        w.local_get(0).i32_load(LEN).local_set(2);
        self.bytes(&mut w, LiveBytes, 2, -8);
        w.local_get(0).local_get(2);
        Self::bucket(&mut w, pool);
        w.local_tee(1).i32_load(NEXT).i32_store(NEXT);
        w.local_get(1).local_get(0).i32_store(NEXT).end().end();
        f
    }

    // Transfer one owning reference to a unique block. A complete overwrite
    // needs no copy even if another value still observes the old elements.
    // The second argument is the row width in words. Trimming takes a third
    // argument, the number of trailing rows to discard. Only the surviving
    // prefix needs a copy when another observer still owns the old block.
    fn unique(self, op: Op) -> Function {
        let trim = matches!(op, Op::TrimArray);
        let overwrite = matches!(op, Op::Overwrite);
        let count = if trim { 3 } else { 2 };
        let (words, new) = (count + 1, count + 2);
        let mut f = Function::new([(3, I32)]);
        let mut w = f.instructions();
        if trim {
            // Empty pops and zero-length removals leave the handle alone.
            // Compare unsigned before narrowing to reject negative counts.
            w.local_get(2)
                .i64_eqz()
                .local_get(2)
                .local_get(0)
                .i32_load(COUNT)
                .local_tee(count)
                .i64_extend_i32_u()
                .i64_gt_u()
                .i32_or()
                .if_(Empty)
                .local_get(0)
                .return_()
                .end();
            w.local_get(count)
                .local_get(2)
                .i32_wrap_i64()
                .i32_sub()
                .local_set(count);
        }
        w.local_get(0)
            .i32_load(REFS)
            .i32_const(1)
            .i32_eq()
            .if_(Empty);
        self.count(&mut w, InPlace, 1);
        if trim {
            w.local_get(0)
                .i32_const(0)
                .local_get(count)
                .call(self.id(Op::Children));
            w.local_get(0).local_get(count).i32_store(COUNT);
        } else if overwrite {
            w.local_get(0)
                .i32_const(0)
                .i32_const(0)
                .call(self.id(Op::Children));
        }
        w.local_get(0).return_().end();
        if !trim {
            w.local_get(0).i32_load(COUNT).local_set(count);
        }
        w.local_get(count)
            .local_get(1)
            .i32_mul()
            .local_tee(words)
            .call(self.id(Op::Alloc))
            .local_set(new);
        w.local_get(new).local_get(count).i32_store(COUNT);
        w.local_get(new)
            .local_get(0)
            .i32_load(STRIDE)
            .i32_store(STRIDE);
        if !overwrite {
            w.local_get(new)
                .i32_const(HEADER)
                .i32_add()
                .local_get(0)
                .i32_const(HEADER)
                .i32_add();
            w.local_get(words).i32_const(8).i32_mul().memory_copy(0, 0);
            w.local_get(new)
                .i32_const(1)
                .i32_const(0)
                .call(self.id(Op::Children));
            self.bytes(&mut w, CopiedBytes, words, 8);
        }
        w.local_get(0)
            .call(self.id(Op::Release))
            .local_get(new)
            .end();
        f
    }

    // Inputs are the old handle, words per row and a reserve target from
    // the Panda policy. Growth and detachment share a single allocation.
    fn grow_array(self) -> Function {
        let mut f = Function::new([(4, I32)]);
        let mut w = f.instructions();
        let (count, words, capacity, new) = (3, 4, 5, 6);
        w.local_get(0)
            .i32_load(COUNT)
            .local_tee(count)
            .local_get(1)
            .i32_mul()
            .local_set(words);
        // Rounded space is usable only if the complete next row fits.
        w.local_get(0)
            .i32_load(LEN)
            .local_get(words)
            .local_get(1)
            .i32_add()
            .i32_ge_u()
            .local_get(0)
            .i32_load(REFS)
            .i32_const(1)
            .i32_eq()
            .i32_and()
            .if_(Empty);
        self.count(&mut w, InPlace, 1);
        w.local_get(0).return_().end();
        // On a detach use the requested room even when the old block had
        // a few free slots. A batch then needs only one allocation.
        // No truncation or wrap is allowed before the bounds check.
        w.local_get(2)
            .local_get(count)
            .i64_extend_i32_u()
            .i64_le_s()
            .local_get(2)
            .i64_const(i64::from(MAX_WORDS))
            .local_get(1)
            .i64_extend_i32_u()
            .i64_div_u()
            .i64_gt_u()
            .i32_or()
            .if_(Empty)
            .unreachable()
            .end();
        w.local_get(2)
            .i32_wrap_i64()
            .local_get(1)
            .i32_mul()
            .local_set(capacity);
        w.local_get(capacity)
            .call(self.id(Op::Alloc))
            .local_tee(new)
            .local_get(count)
            .i32_store(COUNT);
        w.local_get(new)
            .local_get(0)
            .i32_load(STRIDE)
            .i32_store(STRIDE);
        w.local_get(new)
            .i32_const(HEADER)
            .i32_add()
            .local_get(0)
            .i32_const(HEADER)
            .i32_add()
            .local_get(words)
            .i32_const(8)
            .i32_mul()
            .memory_copy(0, 0);
        self.bytes(&mut w, CopiedBytes, words, 8);
        // Transfer initialized children from a unique block. A snapshot
        // instead requires its own references to those same children.
        w.local_get(0)
            .i32_load(REFS)
            .i32_const(1)
            .i32_eq()
            .if_(Empty);
        w.local_get(0).i32_const(0).i32_store(COUNT);
        w.else_()
            .local_get(new)
            .i32_const(1)
            .i32_const(0)
            .call(self.id(Op::Children))
            .end();
        w.local_get(0)
            .call(self.id(Op::Release))
            .local_get(new)
            .end();
        f
    }

    fn hash_text(self) -> Function {
        let mut f = Function::new([(2, I32)]);
        let mut w = f.instructions();
        let (cursor, hash) = (1, 2);
        w.i32_const(0x811c9dc5u32 as i32).local_set(hash);
        w.block(Empty).loop_(Empty);
        w.local_get(cursor)
            .local_get(0)
            .i32_load(COUNT)
            .i32_ge_u()
            .br_if(1);
        w.local_get(0)
            .local_get(cursor)
            .i32_add()
            .i32_load8_u(MemArg {
                align: 0,
                ..field(HEADER as u64)
            });
        w.local_get(hash)
            .i32_xor()
            .i32_const(16_777_619)
            .i32_mul()
            .local_set(hash);
        w.local_get(cursor)
            .i32_const(1)
            .i32_add()
            .local_set(cursor)
            .br(0)
            .end()
            .end();
        w.local_get(0)
            .call(self.id(Op::Release))
            .local_get(hash)
            .i64_extend_i32_u()
            .end();
        f
    }

    fn new_bytes(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        w.local_get(0)
            .i32_wrap_i64()
            .i32_const(7)
            .i32_add()
            .i32_const(3)
            .i32_shr_u();
        w.call(self.id(Op::Alloc))
            .local_tee(2)
            .local_get(0)
            .i32_wrap_i64()
            .i32_store(COUNT);
        w.local_get(2)
            .i32_const(HEADER)
            .i32_add()
            .local_get(1)
            .i32_wrap_i64()
            .local_get(0)
            .i32_wrap_i64()
            .memory_fill(0);
        w.local_get(2).end();
        f
    }

    fn read_byte(self) -> Function {
        let mut f = Function::new([]);
        let mut w = f.instructions();
        w.local_get(2)
            .local_get(1)
            .i64_extend_i32_u()
            .i64_ge_u()
            .if_(Empty);
        w.i64_const(0).i32_const(1).return_().end();
        w.local_get(0)
            .local_get(2)
            .i32_wrap_i64()
            .i32_add()
            .i64_load8_u(MemArg {
                align: 0,
                ..ELEMENT
            })
            .i32_const(0)
            .end();
        f
    }

    fn write_byte(self) -> Function {
        let mut f = Function::new([]);
        let mut w = f.instructions();
        w.local_get(1)
            .local_get(0)
            .i32_load(COUNT)
            .i64_extend_i32_u()
            .i64_ge_u();
        w.local_get(2).i64_const(255).i64_gt_u().i32_or().if_(Empty);
        w.local_get(0)
            .i32_const(crate::records::BOUNDS_TAG)
            .return_()
            .end();
        self.count(&mut w, InPlace, 1);
        w.local_get(0).local_get(1).i32_wrap_i64().i32_add();
        w.local_get(2).i64_store8(MemArg {
            align: 0,
            ..field(HEADER as u64)
        });
        w.local_get(0).i32_const(0).end();
        f
    }

    fn new_array(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        f.instructions()
            .local_get(0)
            .i32_wrap_i64()
            .call(self.id(Op::Alloc))
            .local_tee(2)
            .local_get(0)
            .i32_wrap_i64()
            .i32_store(COUNT)
            .local_get(2)
            .local_get(1)
            .call(self.id(Op::Fill))
            .end();
        f
    }

    fn fill(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        w.block(Empty).loop_(Empty);
        w.local_get(2)
            .local_get(0)
            .i32_load(COUNT)
            .i32_ge_u()
            .br_if(1);
        w.local_get(0).local_get(2).i32_const(8).i32_mul().i32_add();
        w.local_get(1).i64_store(field(HEADER as u64));
        w.local_get(2)
            .i32_const(1)
            .i32_add()
            .local_set(2)
            .br(0)
            .end()
            .end();
        w.local_get(0).end();
        f
    }

    // Untrusted indices stay i64 until the unsigned check. This also rejects
    // negative inputs and indices whose low 32 bits would fit.
    fn read(self) -> Function {
        let mut f = Function::new([]);
        let mut w = f.instructions();
        w.local_get(2)
            .local_get(1)
            .i64_extend_i32_u()
            .i64_ge_u()
            .if_(Empty);
        // Option[Int] uses tag 0 for Some, 1 for None.
        w.i64_const(0).i32_const(1).return_().end();
        w.local_get(0)
            .local_get(2)
            .i32_wrap_i64()
            .i32_const(8)
            .i32_mul()
            .i32_add();
        w.i64_load(ELEMENT).i32_const(0).end();
        f
    }

    // A view packs its element count above a 32-bit data address.
    // Both comparisons are unsigned, so negative endpoints are invalid.
    fn slice(self) -> Function {
        let mut f = Function::new([]);
        let mut w = f.instructions();
        w.local_get(1).local_get(2).i64_gt_u();
        w.local_get(2)
            .local_get(0)
            .i64_const(32)
            .i64_shr_u()
            .i64_gt_u()
            .i32_or();
        w.if_(Empty)
            .i64_const(0)
            .i32_const(crate::records::BOUNDS_TAG)
            .return_()
            .end();
        w.local_get(2)
            .local_get(1)
            .i64_sub()
            .i64_const(32)
            .i64_shl();
        w.local_get(0)
            .i32_wrap_i64()
            .local_get(1)
            .i32_wrap_i64()
            .local_get(3)
            .i32_mul()
            .i32_add()
            .i64_extend_i32_u()
            .i64_or();
        w.i32_const(0).end();
        f
    }

    fn write(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        w.local_get(1)
            .local_get(0)
            .i32_load(COUNT)
            .i64_extend_i32_u()
            .i64_ge_u()
            .if_(Empty);
        w.local_get(0).i32_load(STRIDE).if_(Empty);
        w.local_get(2)
            .i32_wrap_i64()
            .call(self.id(Op::Release))
            .end();
        w.local_get(0)
            .i32_const(crate::records::BOUNDS_TAG)
            .return_()
            .end();
        w.local_get(0)
            .i32_const(1)
            .call(self.id(Op::Unique))
            .local_tee(0);
        w.local_get(1)
            .i32_wrap_i64()
            .i32_const(8)
            .i32_mul()
            .i32_add();
        w.local_set(3);
        w.local_get(0).i32_load(STRIDE).if_(Empty);
        w.local_get(3)
            .i32_load(field(HEADER as u64))
            .call(self.id(Op::Release))
            .end();
        w.local_get(3).local_get(2).i64_store(field(HEADER as u64));
        w.local_get(0).i32_const(0).end();
        f
    }
}
