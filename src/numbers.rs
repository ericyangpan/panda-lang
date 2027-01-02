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

// Every binary64 rounding midpoint has at most 768 significant decimal
// digits. For negative powers of two its coefficient is below 2^54 * 5^1075
// (< 10^768), and positive powers need at most 309 digits.
const MIDPOINT_DIGITS: usize = 768;

/// Convert a complete decimal token after the caller checks its grammar.
pub fn float_token(token: &str) -> Option<f64> {
    let value = if token.len() <= MIDPOINT_DIGITS {
        token.parse().ok()?
    } else {
        long_float(token)?
    };
    value.is_finite().then_some(value)
}

fn long_float(token: &str) -> Option<f64> {
    use std::io::Write;

    // Some float parsers bound the exponent before accounting for the
    // mantissa length. Combine them first. An exponent outside i32 cannot
    // be cancelled by the digits of a token limited to 16 MiB.
    let (base, exp) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let power = exp.parse::<i32>().unwrap_or(if exp.starts_with('-') {
        i32::MIN
    } else {
        i32::MAX
    });
    let fraction = base.split_once('.').map_or(0, |(_, tail)| tail.len());
    let mut exponent = i64::from(power) - fraction as i64;
    let mut digits = base
        .bytes()
        .filter(u8::is_ascii_digit)
        .skip_while(|&d| d == b'0');
    // Allow space for the sign, a sticky digit, 'e' and a signed i64.
    let mut buffer = [0u8; MIDPOINT_DIGITS + 24];
    let negative = base.starts_with('-');
    buffer[0] = b'-';
    let mut end = usize::from(negative);
    for digit in digits.by_ref().take(MIDPOINT_DIGITS) {
        buffer[end] = digit;
        end += 1;
    }
    if end == usize::from(negative) {
        return Some(if negative { -0.0 } else { 0.0 });
    }
    // Beyond the last possible midpoint digit, one nonzero digit preserves
    // which side of every tie the original token lies on.
    let mut nonzero = false;
    for digit in digits {
        exponent += 1;
        nonzero |= digit != b'0';
    }
    if nonzero {
        buffer[end] = b'1';
        end += 1;
        exponent -= 1;
    }
    let mut tail = &mut buffer[end..];
    write!(tail, "e{exponent}").ok()?;
    let remaining = tail.len();
    std::str::from_utf8(&buffer[..buffer.len() - remaining])
        .ok()?
        .parse()
        .ok()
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

#[allow(dead_code)] // Used by the standalone SDK.
pub fn float_to_int(value: f64, round: bool) -> Result<i64, i32> {
    if !value.is_finite() {
        return Err(NONFINITE);
    }
    let n = if round {
        value.round_ties_even()
    } else {
        value
    };
    if !(-9223372036854775808.0..9223372036854775808.0).contains(&n) {
        return Err(OVERFLOW);
    }
    if n.fract() != 0.0 {
        return Err(PRECISION_LOSS);
    }
    Ok(n as i64)
}
