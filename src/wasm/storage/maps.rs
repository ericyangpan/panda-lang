//! Dense entries preserve insertion order. The second region has two hash
//! slots per entry and stores one-based entry indices, with zero for empty.
//! Each dense entry owns one string and stores an optional tag and an i64.
use super::*;

const ENTRY: i32 = 16;
const KEY: MemArg = field(0);
const TAG: MemArg = field(4);
const VALUE: MemArg = field(8);

impl Storage {
    pub(super) fn map_new(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        // A map of capacity C has C * (16 + 2*4) bytes. All growth doubles C.
        w.local_get(0)
            .i32_const(1 << 25)
            .i32_gt_u()
            .if_(Empty)
            .unreachable()
            .end();
        w.local_get(0)
            .i32_const(3)
            .i32_mul()
            .call(self.id(Op::Alloc))
            .local_set(1);
        w.local_get(1).i32_const(ENTRY).i32_store(STRIDE);
        w.local_get(1)
            .i32_const(HEADER)
            .i32_add()
            .local_get(0)
            .i32_const(ENTRY)
            .i32_mul()
            .i32_add();
        w.i32_const(0)
            .local_get(0)
            .i32_const(8)
            .i32_mul()
            .memory_fill(0);
        w.local_get(1).end();
        f
    }

    // Both arguments are borrowed. Return the address of a hash slot and
    // either the existing entry address or zero for an unoccupied slot.
    pub(super) fn map_find(self) -> Function {
        let mut f = Function::new([(8, I32)]);
        let mut w = f.instructions();
        let (cursor, hash, capacity, mask, base, slot, idx, entry) = (2, 3, 4, 5, 6, 7, 8, 9);
        w.i32_const(0x811c9dc5u32 as i32).local_set(hash);
        w.block(Empty).loop_(Empty);
        w.local_get(cursor)
            .local_get(1)
            .i32_load(COUNT)
            .i32_ge_u()
            .br_if(1);
        w.local_get(1)
            .local_get(cursor)
            .i32_add()
            .i32_load8_u(MemArg {
                align: 0,
                ..field(HEADER as u64)
            });
        w.local_get(hash)
            .i32_xor()
            .i32_const(16777619)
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
            .i32_load(LEN)
            .i32_const(3)
            .i32_div_u()
            .local_tee(capacity);
        w.i32_const(2)
            .i32_mul()
            .i32_const(1)
            .i32_sub()
            .local_set(mask);
        w.local_get(0).i32_const(HEADER).i32_add().local_tee(0);
        w.local_get(capacity)
            .i32_const(ENTRY)
            .i32_mul()
            .i32_add()
            .local_set(base);
        w.loop_(Empty);
        w.local_get(hash)
            .local_get(mask)
            .i32_and()
            .i32_const(4)
            .i32_mul();
        w.local_get(base)
            .i32_add()
            .local_tee(slot)
            .i32_load(KEY)
            .local_tee(idx)
            .i32_eqz()
            .if_(Empty);
        w.local_get(slot).i32_const(0).return_().end();
        w.local_get(0)
            .local_get(idx)
            .i32_const(1)
            .i32_sub()
            .i32_const(ENTRY)
            .i32_mul()
            .i32_add();
        w.local_tee(entry)
            .i32_load(KEY)
            .local_get(1)
            .i32_const(1)
            .call(self.id(Op::CompareText))
            .if_(Empty);
        w.local_get(slot).local_get(entry).return_().end();
        w.local_get(hash)
            .i32_const(1)
            .i32_add()
            .local_set(hash)
            .br(0)
            .end()
            .unreachable()
            .end();
        f
    }

    // This helper consumes a full, exclusively owned map. Transfer the key
    // references before freeing the old allocation, then rebuild the index.
    pub(super) fn map_grow(self) -> Function {
        let mut f = Function::new([(3, I32)]);
        let (count, new, i) = (1, 2, 3);
        let mut w = f.instructions();
        w.local_get(0)
            .i32_load(COUNT)
            .local_tee(count)
            .i32_const(2)
            .i32_mul();
        w.call(self.id(Op::MapNew)).local_set(new);
        w.local_get(new).local_get(count).i32_store(COUNT);
        w.local_get(new)
            .i32_const(HEADER)
            .i32_add()
            .local_get(0)
            .i32_const(HEADER)
            .i32_add();
        w.local_get(count)
            .i32_const(ENTRY)
            .i32_mul()
            .memory_copy(0, 0);
        self.bytes(&mut w, CopiedBytes, count, ENTRY.into());
        w.local_get(0).i32_const(0).i32_store(COUNT);
        w.local_get(0).call(self.id(Op::Release));
        w.block(Empty).loop_(Empty);
        w.local_get(i).local_get(count).i32_ge_u().br_if(1);
        w.local_get(new)
            .local_get(new)
            .local_get(i)
            .i32_const(ENTRY)
            .i32_mul()
            .i32_add();
        w.i32_load(field(HEADER as u64))
            .call(self.id(Op::MapFind))
            .drop();
        w.local_get(i)
            .i32_const(1)
            .i32_add()
            .local_tee(i)
            .i32_store(KEY);
        w.br(0).end().end();
        w.local_get(new).end();
        f
    }

    pub(super) fn map_insert(self) -> Function {
        let mut f = Function::new([(3, I32)]);
        let mut w = f.instructions();
        let (slot, entry, count) = (4, 5, 6);
        w.local_get(0)
            .i32_const(1)
            .call(self.id(Op::Unique))
            .local_tee(0);
        w.local_get(1)
            .call(self.id(Op::MapFind))
            .local_set(entry)
            .local_set(slot);
        w.local_get(entry).i32_eqz().if_(Empty);
        w.local_get(0)
            .i32_load(COUNT)
            .local_tee(count)
            .i32_const(3)
            .i32_mul();
        w.local_get(0).i32_load(LEN).i32_eq().if_(Empty);
        w.local_get(0).call(self.id(Op::MapGrow)).local_tee(0);
        w.local_get(1)
            .call(self.id(Op::MapFind))
            .drop()
            .local_set(slot)
            .end();
        w.local_get(0).i32_const(HEADER).i32_add();
        w.local_get(count)
            .i32_const(ENTRY)
            .i32_mul()
            .i32_add()
            .local_tee(entry)
            .local_get(1)
            .i32_store(KEY);
        w.local_get(slot)
            .local_get(count)
            .i32_const(1)
            .i32_add()
            .local_tee(count)
            .i32_store(KEY);
        w.local_get(0).local_get(count).i32_store(COUNT);
        w.else_().local_get(1).call(self.id(Op::Release)).end();
        w.local_get(entry).local_get(2).i64_store(VALUE);
        w.local_get(entry).local_get(3).i32_store(TAG);
        w.local_get(0).end();
        f
    }

    // The outer tag reports key presence independently of a stored None.
    pub(super) fn map_lookup(self) -> Function {
        let mut f = Function::new([(1, I32)]);
        let mut w = f.instructions();
        w.local_get(0)
            .local_get(1)
            .call(self.id(Op::MapFind))
            .local_set(2)
            .drop();
        w.local_get(1).call(self.id(Op::Release));
        w.local_get(2).i32_eqz().if_(Empty);
        w.i64_const(0).i32_const(0).i32_const(1).return_().end();
        w.local_get(2)
            .i64_load(VALUE)
            .local_get(2)
            .i32_load(TAG)
            .i32_const(0)
            .end();
        f
    }
}
