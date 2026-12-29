//! Numeric conventions shared by constant evaluation and standalone native programs.

pub const OVERFLOW: i32 = 1;
pub const DIVISION_BY_ZERO: i32 = 4;
pub const INEXACT_DIVISION: i32 = 5;
pub const PRECISION_LOSS: i32 = 6;
pub const NONFINITE: i32 = 7;

pub fn float_text(value: f64) -> String {
    let shortest = value.to_string();
    // Resolve decimal ties to even, matching the independent JS host.
    if let Some((_, frac)) = shortest.split_once('.') {
        let candidate = format!("{:.*}", frac.len(), value);
        if candidate.parse::<f64>() == Ok(value) {
            return candidate;
        }
    }
    shortest
}

pub fn exact_float(n: i64) -> Result<f64, i32> {
    let value = n as f64;
    if value as i128 == i128::from(n) {
        Ok(value)
    } else {
        Err(PRECISION_LOSS)
    }
}

pub fn quotient(x: i64, y: i64, floor: bool) -> Result<i64, i32> {
    if y == 0 {
        return Err(DIVISION_BY_ZERO);
    }
    let q = x.checked_div(y).ok_or(OVERFLOW)?;
    if x % y == 0 {
        Ok(q)
    } else if !floor {
        Err(INEXACT_DIVISION)
    } else {
        Ok(q - i64::from((x ^ y) < 0))
    }
}

pub fn remainder(x: i64, y: i64) -> Result<i64, i32> {
    match y {
        0 => Err(DIVISION_BY_ZERO),
        -1 => Ok(0),
        _ => {
            let r = x % y;
            Ok(if r != 0 && (x ^ y) < 0 { r + y } else { r })
        }
    }
}
