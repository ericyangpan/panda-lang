//! Canonical finite decimal values. The low 113 bits hold a magnitude, the
//! next six hold the scale, and the high bit is the sign. Zero has no sign.
//! Arithmetic uses a fixed workspace large enough for two 34-digit inputs
//! and 34 additional quotient digits. No binary floats enter these operations.
use super::numbers::{DIVISION_BY_ZERO, INEXACT_DIVISION, NONFINITE, OVERFLOW, PRECISION_LOSS};
use std::cmp::Ordering;

pub const ADD: i32 = 0;
pub const SUB: i32 = 1;
pub const MUL: i32 = 2;
pub const DIV: i32 = 3;
pub const ROUND: i32 = 4;
const SIGN: u128 = 1 << 127;
const MASK: u128 = (1 << 113) - 1;
const LIMIT: u128 = 10u128.pow(34);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Decimal(pub u128);

impl Decimal {
    fn new(neg: bool, mut n: u128, mut scale: u32, loss: i32) -> Result<Self, i32> {
        if n == 0 {
            return Ok(Self(0));
        }
        while scale > 0 && n.is_multiple_of(10) {
            n /= 10;
            scale -= 1;
        }
        if n >= LIMIT || scale > 34 {
            return Err(if scale == 0 { OVERFLOW } else { loss });
        }
        Ok(Self(
            (if neg { SIGN } else { 0 }) | (u128::from(scale) << 113) | n,
        ))
    }

    fn neg(self) -> bool {
        self.0 & SIGN != 0
    }
    fn scale(self) -> u32 {
        ((self.0 >> 113) & 63) as u32
    }
    fn magnitude(self) -> u128 {
        self.0 & MASK
    }

    pub fn parse(digits: &str, negative: bool) -> Result<Self, i32> {
        let (base, exponent) = if let Some((base, exp)) = digits.split_once(['e', 'E']) {
            (base, exp.parse::<i32>().map_err(|_| OVERFLOW)?)
        } else {
            (digits, 0)
        };
        let fraction = base.split_once('.').map_or(0, |(_, frac)| frac.len());
        let mut scale = fraction as i64 - i64::from(exponent);
        let mut coefficient = 0u128;
        let mut zeros = 0i64;
        for digit in base.bytes().filter(|&d| d != b'.') {
            if digit == b'0' {
                if coefficient != 0 {
                    zeros += 1;
                }
                continue;
            }
            if !digit.is_ascii_digit() || zeros >= 34 {
                return Err(PRECISION_LOSS);
            }
            coefficient = coefficient
                .checked_mul(10u128.pow(zeros as u32 + 1))
                .and_then(|v| v.checked_add(u128::from(digit - b'0')))
                .filter(|&v| v < LIMIT)
                .ok_or(PRECISION_LOSS)?;
            zeros = 0;
        }
        if coefficient == 0 {
            return Ok(Self(0));
        }
        scale -= zeros;
        if !(-33..=34).contains(&scale) {
            return Err(if scale < 0 { OVERFLOW } else { PRECISION_LOSS });
        }
        if scale < 0 {
            coefficient = coefficient
                .checked_mul(10u128.pow((-scale) as u32))
                .ok_or(OVERFLOW)?;
            scale = 0;
        }
        Self::new(negative, coefficient, scale as u32, PRECISION_LOSS)
    }

    /// Convert a complete decimal token after the caller checks its grammar.
    /// A zero coefficient stays exact even if the exponent cannot fit in i32.
    pub fn from_token(token: &str) -> Option<Self> {
        let digits = token.strip_prefix(['+', '-']).unwrap_or(token);
        Self::parse(digits, token.starts_with('-'))
            .ok()
            .or_else(|| {
                digits
                    .trim_start_matches(['0', '.'])
                    .starts_with(['e', 'E'])
                    .then_some(Self(0))
            })
    }

    pub fn from_int(n: i64) -> Self {
        Self(u128::from(n.unsigned_abs()) | if n < 0 { SIGN } else { 0 })
    }

    pub fn from_float(value: f64, round: bool) -> Result<Self, i32> {
        if !value.is_finite() {
            return Err(NONFINITE);
        }
        let v = value.abs();
        if v == 0.0 {
            return Ok(Self(0));
        }
        let integer = v as u128;
        if integer >= LIMIT {
            return Err(OVERFLOW);
        }
        if v.fract() == 0.0 {
            return Self::new(value < 0.0, integer, 0, PRECISION_LOSS);
        }
        if round {
            let places = if integer == 0 {
                34
            } else {
                33 - integer.ilog10() as usize
            };
            return Self::parse(&format!("{v:.places$}"), value < 0.0);
        }
        // Reduce the binary fraction first. An odd mantissa over 2^k needs
        // exactly k decimal places, with a coefficient of mantissa * 5^k.
        let bits = v.to_bits();
        let exponent = (bits >> 52) as u32;
        if exponent == 0 {
            return Err(PRECISION_LOSS);
        }
        let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
        let twos = mantissa.trailing_zeros();
        let scale = 1075 - exponent - twos;
        if scale > 34 {
            return Err(PRECISION_LOSS);
        }
        let n = u128::from(mantissa >> twos)
            .checked_mul(5u128.pow(scale))
            .ok_or(PRECISION_LOSS)?;
        Self::new(value < 0.0, n, scale, PRECISION_LOSS)
    }

    pub fn to_float(self, round: bool) -> Result<f64, i32> {
        let candidate = self
            .to_string()
            .parse::<f64>()
            .expect("finite decimal digits");
        if round || Self::from_float(candidate, false) == Ok(self) {
            Ok(candidate)
        } else {
            Err(PRECISION_LOSS)
        }
    }

    pub fn to_int(self, round: bool) -> Result<i64, i32> {
        let denominator = 10u128.pow(self.scale());
        let mut q = self.magnitude() / denominator;
        let r = self.magnitude() % denominator;
        let max = i64::MAX as u128 + u128::from(self.neg());
        if round && (2 * r > denominator || 2 * r == denominator && q % 2 == 1) {
            q += 1;
        }
        if q > max || !round && q == max && r != 0 {
            return Err(OVERFLOW);
        }
        if !round && r != 0 {
            return Err(PRECISION_LOSS);
        }
        Ok(if self.neg() {
            (q as i64).wrapping_neg()
        } else {
            q as i64
        })
    }

    pub fn compare(self, rhs: Self) -> Ordering {
        if self.neg() != rhs.neg() {
            return rhs.neg().cmp(&self.neg());
        }
        let scale = self.scale().max(rhs.scale());
        let a = Digits::scaled(self, scale - self.scale());
        let b = Digits::scaled(rhs, scale - rhs.scale());
        if self.neg() { b.cmp(&a) } else { a.cmp(&b) }
    }

    pub fn arithmetic(self, other: Self, op: i32, places: u32) -> Result<Self, i32> {
        let neg = self.neg() ^ other.neg();
        match op {
            ADD | SUB => {
                let scale = self.scale().max(other.scale());
                let mut a = Digits::scaled(self, scale - self.scale());
                let mut b = Digits::scaled(other, scale - other.scale());
                if neg == (op == SUB) {
                    a.add(&b);
                    a.finish(self.neg(), scale, PRECISION_LOSS)
                } else if a >= b {
                    a.sub(&b);
                    a.finish(self.neg(), scale, PRECISION_LOSS)
                } else {
                    b.sub(&a);
                    b.finish(!self.neg(), scale, PRECISION_LOSS)
                }
            }
            MUL => Digits::product(self, other).finish(
                neg,
                self.scale() + other.scale(),
                PRECISION_LOSS,
            ),
            DIV | ROUND => {
                if other.magnitude() == 0 {
                    return Err(DIVISION_BY_ZERO);
                }
                let scale = if op == DIV { 34 } else { places };
                let numerator = Digits::scaled(self, other.scale() + scale);
                let denominator = Digits::scaled(other, self.scale());
                let (mut q, mut r) = numerator.div_rem(&denominator);
                if op == ROUND {
                    let copy = r;
                    r.add(&copy);
                    if r > denominator || r == denominator && q.0[WIDTH - 1] % 2 == 1 {
                        q.add(&Digits::scaled(Self(1), 0));
                    }
                } else if r != Digits::ZERO {
                    if q.outside(scale) || q.at_limit(scale) {
                        return Err(OVERFLOW);
                    }
                    return Err(INEXACT_DIVISION);
                }
                q.finish(neg, scale, INEXACT_DIVISION)
            }
            _ => unreachable!("invalid decimal operation"),
        }
    }
}

impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.neg() {
            f.write_str("-")?;
        }
        let n = self.magnitude();
        let scale = self.scale() as usize;
        if scale == 0 {
            return write!(f, "{n}");
        }
        let p = 10u128.pow(scale as u32);
        write!(f, "{}.{:0scale$}", n / p, n % p)
    }
}

// Most significant digit first. The largest intermediate is a 34-digit
// numerator shifted by 68 decimal places. Two extra digits cover carries.
const WIDTH: usize = 104;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Digits([u8; WIDTH]);

impl Digits {
    const ZERO: Self = Self([0; WIDTH]);

    fn scaled(value: Decimal, shift: u32) -> Self {
        let mut out = Self::ZERO;
        let mut n = value.magnitude();
        let mut i = WIDTH - shift as usize;
        while n != 0 {
            i -= 1;
            out.0[i] = (n % 10) as u8;
            n /= 10;
        }
        out
    }

    fn add(&mut self, b: &Self) {
        let mut carry = 0;
        for (x, y) in self.0.iter_mut().zip(b.0.iter()).rev() {
            let n = *x + y + carry;
            *x = n % 10;
            carry = n / 10;
        }
        debug_assert_eq!(carry, 0);
    }

    fn sub(&mut self, b: &Self) {
        let mut borrow = 0;
        for (x, y) in self.0.iter_mut().zip(b.0.iter()).rev() {
            let n = 10 + *x - y - borrow;
            *x = n % 10;
            borrow = u8::from(n < 10);
        }
        debug_assert_eq!(borrow, 0);
    }

    fn product(a: Decimal, b: Decimal) -> Self {
        let left = Self::scaled(a, 0);
        let right = Self::scaled(b, 0);
        let mut sums = [0u16; WIDTH];
        for i in 0..34 {
            for j in 0..34 {
                sums[WIDTH - 1 - i - j] +=
                    u16::from(left.0[WIDTH - 1 - i] * right.0[WIDTH - 1 - j]);
            }
        }
        let mut out = Self::ZERO;
        let mut carry = 0;
        for (digit, n) in out.0.iter_mut().zip(sums).rev() {
            let n = n + carry;
            *digit = (n % 10) as u8;
            carry = n / 10;
        }
        out
    }

    fn div_rem(self, divisor: &Self) -> (Self, Self) {
        let mut q = Self::ZERO;
        let mut r = Self::ZERO;
        for (digit, quotient) in self.0.into_iter().zip(&mut q.0) {
            r.0.copy_within(1.., 0);
            r.0[WIDTH - 1] = digit;
            while r >= *divisor {
                r.sub(divisor);
                *quotient += 1;
            }
        }
        (q, r)
    }

    fn at_limit(&self, scale: u32) -> bool {
        let end = WIDTH - scale as usize;
        self.0[end - 34..end].iter().all(|&x| x == 9)
    }

    fn outside(&self, scale: u32) -> bool {
        let end = WIDTH - scale as usize;
        self.0[..end - 34].iter().any(|&x| x != 0)
            || self.at_limit(scale) && self.0[end..].iter().any(|&x| x != 0)
    }

    fn finish(self, negative: bool, mut scale: u32, loss: i32) -> Result<Decimal, i32> {
        if self.outside(scale) {
            return Err(OVERFLOW);
        }
        let mut end = WIDTH;
        while scale > 0 && self.0[end - 1] == 0 {
            scale -= 1;
            end -= 1;
        }
        if scale > 34 || self.0[..end - 34].iter().any(|&x| x != 0) {
            return Err(loss);
        }
        let n = self.0[end - 34..end]
            .iter()
            .fold(0u128, |n, d| n * 10 + u128::from(*d));
        Decimal::new(negative, n, scale, loss)
    }
}

impl Decimal {
    /// Only canonical values cross the split i64 Wasm boundary.
    pub fn unpack(lo: i64, hi: i64) -> Option<Self> {
        let v = Self((lo as u64 as u128) | ((hi as u128) << 64));
        if v.scale() > 34 || v.magnitude() >= LIMIT {
            return None;
        }
        (Self::new(v.neg(), v.magnitude(), v.scale(), PRECISION_LOSS) == Ok(v)).then_some(v)
    }
}
