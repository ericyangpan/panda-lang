//! UTF-8 text views never cross a host boundary. A scan walks a validated
//! byte slice. Only materializing an element or a word allocates storage.
use super::*;
const BYTE: MemArg = MemArg {
    align: 0,
    ..field(0)
};

#[derive(Clone, Copy)]
pub(in crate::wasm) struct Layout {
    indices: u64,
    limit: i32,
    masks: u64,
    pub(super) graphemes: Option<Graphemes>,
}

#[derive(Clone, Copy)]
pub(super) struct Graphemes {
    ranges: i32,
    n: i32,
    edges: i32,
    classes: i32,
}

pub(in crate::wasm) fn layout(data: &mut Vec<u8>, graphemes: bool) -> Layout {
    data.extend(static_header(0));
    let spaces = crate::unicode::spaces();
    let masks = data.len() as u64;
    for mask in &spaces.masks {
        data.extend(mask.to_le_bytes());
    }
    let indices = data.len() as u64;
    data.extend_from_slice(&spaces.indices);
    data.resize(data.len().next_multiple_of(8), 0);
    Layout {
        masks,
        indices,
        limit: (spaces.indices.len() * 32) as i32,
        graphemes: graphemes.then(|| boundaries(data)),
    }
}

fn boundaries(data: &mut Vec<u8>) -> Graphemes {
    let t = crate::unicode::tables();
    let ranges = data.len() as i32;
    for w in &t.ranges {
        data.extend(w.to_le_bytes())
    }
    let edges = data.len() as i32;
    data.extend_from_slice(&t.edges);
    data.resize(data.len().next_multiple_of(8), 0);
    Graphemes {
        ranges,
        n: t.ranges.len() as i32,
        edges,
        classes: t.classes as i32,
    }
}

// (start) -> (next byte, scalar). Text has already passed UTF-8 validation.
pub(super) fn decode() -> Function {
    let mut f = Function::new([(2, I32)]);
    let mut w = f.instructions();
    let (cp, more) = (1, 2);
    w.local_get(0).i32_load8_u(BYTE).local_set(cp);
    w.local_get(0).i32_const(1).i32_add().local_set(0);
    w.local_get(cp).i32_const(128).i32_lt_u().if_(Empty);
    w.local_get(0).local_get(cp).return_().end();
    w.local_get(cp).i32_const(224).i32_ge_u();
    w.local_get(cp)
        .i32_const(240)
        .i32_ge_u()
        .i32_add()
        .i32_const(1)
        .i32_add()
        .local_set(more);
    w.local_get(cp)
        .i32_const(63)
        .local_get(more)
        .i32_shr_u()
        .i32_and()
        .local_set(cp);
    w.loop_(Empty);
    w.local_get(cp).i32_const(6).i32_shl();
    w.local_get(0)
        .i32_load8_u(BYTE)
        .i32_const(63)
        .i32_and()
        .i32_or()
        .local_set(cp);
    w.local_get(0).i32_const(1).i32_add().local_set(0);
    w.local_get(more)
        .i32_const(1)
        .i32_sub()
        .local_tee(more)
        .br_if(0)
        .end();
    w.local_get(0).local_get(cp).end();
    f
}

pub(super) fn category(t: Graphemes) -> Function {
    let mut f = Function::new([(3, I32)]);
    let mut w = f.instructions();
    let (lo, hi, mid) = (1, 2, 3);
    let entry = field(t.ranges as u64);
    w.i32_const(t.n).local_set(hi);
    w.block(Empty).loop_(Empty);
    w.local_get(hi)
        .local_get(lo)
        .i32_sub()
        .i32_const(1)
        .i32_le_u()
        .br_if(1);
    w.local_get(hi)
        .local_get(lo)
        .i32_add()
        .i32_const(1)
        .i32_shr_u()
        .local_tee(mid);
    w.i32_const(4)
        .i32_mul()
        .i32_load(entry)
        .i32_const(8)
        .i32_shr_u()
        .local_get(0)
        .i32_le_u();
    w.if_(Empty)
        .local_get(mid)
        .local_set(lo)
        .else_()
        .local_get(mid)
        .local_set(hi)
        .end()
        .br(0);
    w.end().end();
    w.local_get(lo)
        .i32_const(4)
        .i32_mul()
        .i32_load(entry)
        .i32_const(255)
        .i32_and()
        .end();
    f
}

impl Storage {
    // (start, end, graphemes) -> first boundary strictly after start
    pub(super) fn next_segment(self, t: Option<Graphemes>) -> Function {
        let mut f = Function::new([(3, I32)]);
        let (state, next, edge) = (3, 4, 5);
        let mut w = f.instructions();
        let Some(t) = t else {
            w.local_get(0).call(self.id(Op::Decode)).drop().end();
            return f;
        };
        w.local_get(2).i32_eqz().if_(Empty);
        w.local_get(0)
            .call(self.id(Op::Decode))
            .drop()
            .return_()
            .end();
        w.block(Empty).loop_(Empty);
        w.local_get(0).local_get(1).i32_ge_u().br_if(1);
        w.local_get(0)
            .call(self.id(Op::Decode))
            .call(self.id(Op::Category));
        w.local_get(state).i32_const(t.classes).i32_mul().i32_add();
        w.i32_load8_u(MemArg {
            align: 0,
            ..field(t.edges as u64)
        })
        .local_set(edge)
        .local_set(next);
        w.local_get(edge).i32_const(1).i32_and().br_if(1);
        w.local_get(edge).i32_const(1).i32_shr_u().local_set(state);
        w.local_get(next).local_set(0).br(0).end().end();
        w.local_get(0).end();
        f
    }

    pub(super) fn count_segments(self) -> Function {
        let mut f = Function::new([(3, I32)]);
        let (ptr, end, count) = (2, 3, 4);
        let mut w = f.instructions();
        w.local_get(0).i32_wrap_i64().local_tee(ptr);
        w.local_get(0)
            .i64_const(32)
            .i64_shr_u()
            .i32_wrap_i64()
            .i32_add()
            .local_set(end);
        w.block(Empty).loop_(Empty);
        w.local_get(ptr).local_get(end).i32_ge_u().br_if(1);
        w.local_get(ptr)
            .local_get(end)
            .local_get(1)
            .call(self.id(Op::NextSegment))
            .local_set(ptr);
        w.local_get(count)
            .i32_const(1)
            .i32_add()
            .local_set(count)
            .br(0)
            .end()
            .end();
        w.local_get(count).i64_extend_i32_u().end();
        f
    }

    pub(super) fn copy_text(self) -> Function {
        let mut f = Function::new([(2, I32)]);
        let (len, out) = (2, 3);
        let mut w = f.instructions();
        w.local_get(1).local_get(0).i32_sub().local_tee(len);
        w.i32_const(7)
            .i32_add()
            .i32_const(3)
            .i32_shr_u()
            .call(self.id(Op::Alloc));
        w.local_tee(out).local_get(len).i32_store(COUNT);
        w.local_get(out)
            .i32_const(HEADER)
            .i32_add()
            .local_get(0)
            .local_get(len)
            .memory_copy(0, 0);
        self.bytes(&mut w, CopiedBytes, len, 1);
        w.local_get(out).end();
        f
    }

    // Return (start, stop, resume) for the next nonempty run. Start zero
    // means exhausted. A text payload always follows a nonzero header.
    pub(super) fn next_word(self, layout: Layout) -> Function {
        let mut f = Function::new([(3, I32)]);
        let (ptr, end, start, next, cp) = (0, 1, 2, 3, 4);
        let mut w = f.instructions();
        w.block(Empty).loop_(Empty);
        w.local_get(ptr).local_get(end).i32_eq().br_if(1);
        w.local_get(ptr)
            .call(self.id(Op::Decode))
            .local_set(cp)
            .local_set(next);
        // Wasm i32 shifts use the low five bits of the shift count.
        w.local_get(cp)
            .i32_const(layout.limit)
            .i32_lt_u()
            .if_(wasm_encoder::BlockType::Result(I32));
        w.local_get(cp)
            .i32_const(5)
            .i32_shr_u()
            .i32_load8_u(MemArg {
                offset: layout.indices,
                ..BYTE
            })
            .i32_const(2)
            .i32_shl()
            .i32_load(MemArg {
                align: 2,
                ..field(layout.masks)
            })
            .local_get(cp)
            .i32_shr_u()
            .i32_const(1)
            .i32_and()
            .else_()
            .i32_const(0)
            .end();
        w.if_(Empty);
        w.local_get(start).if_(Empty);
        w.local_get(start)
            .local_get(ptr)
            .local_get(next)
            .return_()
            .end();
        w.else_()
            .local_get(start)
            .i32_eqz()
            .if_(Empty)
            .local_get(ptr)
            .local_set(start)
            .end()
            .end();
        w.local_get(next).local_set(ptr).br(0).end().end();
        w.local_get(start).local_get(end).local_get(end).end();
        f
    }

    // With no destination only count runs. The materializing pass writes to
    // exactly that many slots and preserves both spelling and source order.
    pub(super) fn split(self) -> Function {
        let mut f = Function::new([(5, I32)]);
        let (ptr, end, count, start, stop) = (2, 3, 4, 5, 6);
        let mut w = f.instructions();
        w.local_get(0).i32_const(HEADER).i32_add().local_tee(ptr);
        w.local_get(0).i32_load(COUNT).i32_add().local_set(end);
        w.block(Empty).loop_(Empty);
        w.local_get(ptr)
            .local_get(end)
            .call(self.id(Op::NextWord))
            .local_set(ptr)
            .local_set(stop)
            .local_tee(start)
            .i32_eqz()
            .br_if(1);
        w.local_get(1).if_(Empty);
        w.local_get(1)
            .local_get(count)
            .i32_const(8)
            .i32_mul()
            .i32_add();
        w.local_get(start)
            .local_get(stop)
            .call(self.id(Op::CopyText))
            .i64_extend_i32_u()
            .i64_store(field(HEADER as u64));
        w.end();
        w.local_get(count).i32_const(1).i32_add().local_set(count);
        w.br(0).end().end();
        w.local_get(count).end();
        f
    }

    pub(super) fn words(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        w.local_get(0)
            .i32_const(0)
            .call(self.id(Op::Split))
            .call(self.id(Op::Alloc))
            .local_tee(1);
        w.i32_const(8).i32_store(STRIDE);
        w.local_get(1)
            .local_get(0)
            .local_get(1)
            .call(self.id(Op::Split))
            .i32_store(COUNT);
        w.local_get(0).call(self.id(Op::Release));
        w.local_get(1).end();
        f
    }
}
