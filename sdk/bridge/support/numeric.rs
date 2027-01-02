use super::{decimal::Decimal, numbers};

fn decimal(lo: i64, hi: i64) -> Decimal {
    Decimal(u128::from(lo as u64) | ((hi as u128) << 64))
}

fn encode(value: Result<Decimal, i32>, out: &mut [i64; 2]) -> i64 {
    match value {
        Ok(n) => {
            *out = [n.0 as i64, (n.0 >> 64) as i64];
            0
        }
        Err(tag) => i64::from(tag),
    }
}

fn scalar(value: Result<i64, i32>, out: &mut [i64; 2]) -> i64 {
    match value {
        Ok(n) => {
            out[0] = n;
            0
        }
        Err(tag) => i64::from(tag),
    }
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_float_int(round: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let n = f64::from_bits(args[0] as u64);
    scalar(numbers::float_to_int(n, round != 0), out)
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_int_float(_: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    scalar(
        numbers::exact_float(args[0]).map(|f| f.to_bits() as i64),
        out,
    )
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_int_decimal(_: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    encode(Ok(Decimal::from_int(args[0])), out)
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_float_decimal(round: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let n = f64::from_bits(args[0] as u64);
    encode(Decimal::from_float(n, round != 0), out)
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_decimal_int(round: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    scalar(decimal(args[0], args[1]).to_int(round != 0), out)
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_decimal_float(round: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let f = decimal(args[0], args[1]).to_float(round != 0);
    scalar(f.map(|f| f.to_bits() as i64), out)
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_compare(_: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let [a, b, c, d] = *args;
    out[0] = decimal(a, b).compare(decimal(c, d)) as i64;
    0
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_arithmetic(op: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let [a, b, c, d] = *args;
    let x = decimal(a, b);
    let y = decimal(c, d);
    encode(x.arithmetic(y, op as i32, (op >> 32) as u32), out)
}
