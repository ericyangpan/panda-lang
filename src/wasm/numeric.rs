//! A Float travels as its i64 bits. Numeric instructions operate on f64.
//! A saturating truncation is only a candidate, guarded by explicit checks.
use super::{BlockType, Body, I32, I64};
use crate::{
    ir::Numeric,
    numbers::{NONFINITE, OVERFLOW, PRECISION_LOSS},
};

const LIMIT: i64 = (9223372036854775808.0_f64).to_bits() as i64;

impl Body<'_> {
    pub(super) fn numeric(&mut self, op: Numeric) {
        let input = self.temp(I64);
        let result = self.temp(I64);
        let w = &mut self.w;
        match op {
            Numeric::IntToFloat { round } => {
                w.local_tee(input).f64_convert_i64_s().i64_reinterpret_f64();
                if !round {
                    // i64::MAX rounds up to 2^63. A saturating round trip alone
                    // would erroneously accept this specific integer.
                    w.local_tee(result).i32_const(PRECISION_LOSS).i32_const(0);
                    w.local_get(result).i64_const(LIMIT).i64_eq();
                    w.local_get(result)
                        .f64_reinterpret_i64()
                        .i64_trunc_sat_f64_s();
                    w.local_get(input).i64_ne().i32_or().select();
                }
            }
            Numeric::FloatToInt { round } => {
                w.f64_reinterpret_i64();
                if round {
                    w.f64_nearest();
                }
                w.i64_reinterpret_f64()
                    .local_tee(input)
                    .f64_reinterpret_i64();
                w.i64_trunc_sat_f64_s().local_tee(result);
                w.local_get(input)
                    .i64_const(i64::MAX)
                    .i64_and()
                    .i64_const(f64::INFINITY.to_bits() as i64)
                    .i64_ge_u()
                    .if_(BlockType::Result(I32))
                    .i32_const(NONFINITE)
                    .else_();
                w.local_get(input)
                    .i64_const(i64::MAX)
                    .i64_and()
                    .i64_const(LIMIT)
                    .i64_ge_u()
                    .local_get(input)
                    .i64_const(LIMIT | i64::MIN)
                    .i64_ne()
                    .i32_and()
                    .if_(BlockType::Result(I32))
                    .i32_const(OVERFLOW)
                    .else_();
                w.i32_const(PRECISION_LOSS).i32_const(0);
                w.local_get(result)
                    .f64_convert_i64_s()
                    .local_get(input)
                    .f64_reinterpret_i64()
                    .f64_ne()
                    .select();
                w.end().end();
            }
        }
    }
}
