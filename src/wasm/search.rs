//! String equality and literal substring search in guest memory.
//! Both strings are valid UTF-8, so a byte match cannot split a scalar.
//! Long needles use Crochemore–Perrin two-way matching, with linear worst
//! case time and no auxiliary buffer or host import.
use super::{HEADER, storage, text::BYTES};
use wasm_encoder::{BlockType::Empty, Function, InstructionSink, MemArg, ValType::I32};

const BYTE: MemArg = MemArg {
    align: 0,
    ..storage::field(HEADER as u64)
};

// Three parameters followed by zero-initialized i32 locals.
const TEXT: u32 = 0;
const NEEDLE: u32 = 1;
const EXACT: u32 = 2;
const LENGTH: u32 = 3;
const SIZE: u32 = 4;
const POS: u32 = 5;
const I: u32 = 6;
const WINDOW: u32 = 7;
const CUT: u32 = 8;
const PERIOD: u32 = 9;
const REMEMBER: u32 = 10;
const OVERLAP: u32 = 11;

/// Modules that use only equality omit the substring algorithm entirely.
pub(super) fn compare(search: bool) -> Function {
    let mut f = Function::new([(if search { 15 } else { 5 }, I32)]);
    let mut w = f.instructions();
    w.local_get(TEXT).i32_load(BYTES).local_set(LENGTH);
    w.local_get(NEEDLE).i32_load(BYTES).local_set(SIZE);
    w.local_get(LENGTH).local_get(SIZE).i32_lt_u();
    w.local_get(EXACT)
        .local_get(LENGTH)
        .local_get(SIZE)
        .i32_ne()
        .i32_and();
    w.i32_or().if_(Empty).i32_const(0).return_().end();
    w.local_get(SIZE)
        .i32_eqz()
        .if_(Empty)
        .i32_const(1)
        .return_()
        .end();
    if search {
        w.local_get(SIZE).i32_const(8).i32_gt_u();
        w.local_get(LENGTH)
            .local_get(SIZE)
            .i32_ne()
            .i32_and()
            .if_(Empty);
        factor(&mut w);
        two_way(&mut w);
        w.i32_const(0).return_().end();
    }
    // A single possible window for equality, at most eight comparisons
    // per window for short substrings.
    windows(&mut w);
    w.i32_const(0).local_set(I);
    w.block(Empty).loop_(Empty);
    w.local_get(I)
        .local_get(SIZE)
        .i32_eq()
        .if_(Empty)
        .i32_const(1)
        .return_()
        .end();
    mismatch(&mut w);
    w.br_if(1);
    increment(&mut w, I);
    w.br(0).end().end();
    increment(&mut w, POS);
    w.br(0).end().end();
    w.i32_const(0).end();
    f
}

fn increment(w: &mut InstructionSink, slot: u32) {
    w.local_get(slot).i32_const(1).i32_add().local_set(slot);
}

// Open an outer loop with a complete needle-sized window at POS.
fn windows(w: &mut InstructionSink) {
    w.block(Empty).loop_(Empty);
    w.local_get(POS)
        .local_get(LENGTH)
        .local_get(SIZE)
        .i32_sub()
        .i32_gt_u()
        .br_if(1);
    w.local_get(TEXT).local_get(POS).i32_add().local_set(WINDOW);
}

fn mismatch(w: &mut InstructionSink) {
    w.local_get(WINDOW).local_get(I).i32_add().i32_load8_u(BYTE);
    w.local_get(NEEDLE)
        .local_get(I)
        .i32_add()
        .i32_load8_u(BYTE)
        .i32_ne();
}

/// Find the maximal suffix in both byte orders. The later starting point
/// gives a critical factorization at CUT and a period of the right half.
/// START and NEXT are suffix starts, I is the current offset inside them.
fn factor(w: &mut InstructionSink) {
    const REVERSE: u32 = 12;
    const START: u32 = 13;
    const NEXT: u32 = 14;
    const STEP: u32 = 15;
    const A: u32 = 16;
    const B: u32 = 17;
    w.loop_(Empty);
    w.i32_const(0).local_set(START);
    w.i32_const(1).local_set(NEXT);
    w.i32_const(0).local_set(I);
    w.i32_const(1).local_set(STEP);
    w.block(Empty).loop_(Empty);
    w.local_get(NEXT)
        .local_get(I)
        .i32_add()
        .local_get(SIZE)
        .i32_ge_u()
        .br_if(1);
    for (base, value) in [(NEXT, A), (START, B)] {
        w.local_get(NEEDLE)
            .local_get(base)
            .i32_add()
            .local_get(I)
            .i32_add()
            .i32_load8_u(BYTE)
            .local_set(value);
    }
    w.local_get(A).local_get(B).i32_eq().if_(Empty);
    increment(w, I);
    w.local_get(I).local_get(STEP).i32_eq().if_(Empty);
    w.local_get(NEXT).local_get(STEP).i32_add().local_set(NEXT);
    w.i32_const(0).local_set(I).end();
    w.else_();
    w.local_get(A)
        .local_get(B)
        .i32_lt_u()
        .local_get(REVERSE)
        .i32_xor()
        .if_(Empty);
    // Skip the losing suffix and the prefix known equal to it.
    w.local_get(NEXT)
        .local_get(I)
        .i32_add()
        .i32_const(1)
        .i32_add()
        .local_tee(NEXT);
    w.local_get(START).i32_sub().local_set(STEP);
    w.else_();
    w.local_get(NEXT).local_set(START);
    increment(w, NEXT);
    w.i32_const(1).local_set(STEP).end();
    w.i32_const(0).local_set(I).end();
    w.br(0).end().end();
    w.local_get(START).local_get(CUT).i32_ge_u().if_(Empty);
    w.local_get(START).local_set(CUT);
    w.local_get(STEP).local_set(PERIOD).end();
    w.local_get(REVERSE)
        .i32_eqz()
        .i32_const(1)
        .local_set(REVERSE)
        .br_if(0)
        .end();

    // The right period is at most SIZE - CUT. Test whether it also
    // repeats the left prefix. Only then can successive windows share it.
    w.i32_const(0).local_set(I);
    w.block(Empty).loop_(Empty);
    w.local_get(I).local_get(CUT).i32_ge_u().br_if(1);
    w.local_get(NEEDLE).local_get(I).i32_add().i32_load8_u(BYTE);
    w.local_get(NEEDLE)
        .local_get(I)
        .i32_add()
        .local_get(PERIOD)
        .i32_add()
        .i32_load8_u(BYTE)
        .i32_ne()
        .br_if(1);
    increment(w, I);
    w.br(0).end().end();
    w.local_get(I).local_get(CUT).i32_eq().if_(Empty);
    w.local_get(SIZE)
        .local_get(PERIOD)
        .i32_sub()
        .local_set(OVERLAP);
    w.else_();
    // A non-periodic needle can shift by max(CUT, SIZE - CUT + 1).
    w.local_get(SIZE)
        .local_get(CUT)
        .i32_sub()
        .i32_const(1)
        .i32_add()
        .local_set(PERIOD);
    w.local_get(CUT).local_get(PERIOD).i32_gt_u().if_(Empty);
    w.local_get(CUT).local_set(PERIOD).end().end();
}

fn two_way(w: &mut InstructionSink) {
    windows(w);
    // Scan the right half forward, skipping known overlap. A mismatch at
    // I rules out every window through POS + I - CUT.
    w.local_get(CUT)
        .local_get(REMEMBER)
        .local_get(CUT)
        .local_get(REMEMBER)
        .i32_gt_u()
        .select()
        .local_set(I);
    w.block(Empty).loop_(Empty);
    w.local_get(I).local_get(SIZE).i32_eq().br_if(1);
    mismatch(w);
    w.if_(Empty);
    w.local_get(POS)
        .local_get(I)
        .i32_add()
        .local_get(CUT)
        .i32_sub()
        .i32_const(1)
        .i32_add()
        .local_set(POS);
    w.i32_const(0).local_set(REMEMBER);
    w.br(3).end();
    increment(w, I);
    w.br(0).end().end();

    // Check the left half backward. When it fails the entire right half
    // still matches, so the next candidate is at least PERIOD bytes away.
    w.local_get(CUT).local_set(I);
    w.block(Empty).loop_(Empty);
    w.local_get(I)
        .local_get(REMEMBER)
        .i32_le_u()
        .if_(Empty)
        .i32_const(1)
        .return_()
        .end();
    w.local_get(I).i32_const(1).i32_sub().local_set(I);
    mismatch(w);
    w.br_if(1).br(0).end().end();
    w.local_get(POS).local_get(PERIOD).i32_add().local_set(POS);
    w.local_get(OVERLAP).local_set(REMEMBER);
    w.br(0).end().end();
}
