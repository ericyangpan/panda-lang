//! Fixed-width, deterministic math services. These imports do not access
//! the guest memory, console, or any other external capability.
use crate::decimal::{ADD, Decimal, ROUND};
use wasmi::{Error, Linker};

fn value(lo: i64, hi: i64) -> Result<Decimal, Error> {
    Decimal::unpack(lo, hi).ok_or_else(|| Error::new("invalid Decimal lanes"))
}
fn round(flag: i32) -> Result<bool, Error> {
    match flag {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::new("invalid rounding policy")),
    }
}
fn pair(result: Result<Decimal, i32>) -> (i64, i64, i32) {
    match result {
        Ok(Decimal(bits)) => (bits as i64, (bits >> 64) as i64, 0),
        Err(e) => (0, 0, e),
    }
}
fn scalar(result: Result<i64, i32>) -> (i64, i32) {
    match result {
        Ok(v) => (v, 0),
        Err(e) => (0, e),
    }
}
pub(super) fn link<T>(linker: &mut Linker<T>) -> Result<(), Error> {
    let ns = "panda.math";
    linker.func_wrap(
        ns,
        "decimal_arithmetic",
        |a: i64, b: i64, c: i64, d: i64, op: i32, scale: i32| -> Result<_, Error> {
            if !(ADD..=ROUND).contains(&op) || !(0..=34).contains(&scale) {
                return Err(Error::new("invalid decimal arithmetic operation"));
            }
            Ok(pair(value(a, b)?.arithmetic(
                value(c, d)?,
                op,
                scale as u32,
            )))
        },
    )?;
    linker.func_wrap(
        ns,
        "decimal_compare",
        |a: i64, b: i64, c: i64, d: i64| -> Result<_, Error> {
            Ok(value(a, b)?.compare(value(c, d)?) as i32)
        },
    )?;
    linker.func_wrap(
        ns,
        "decimal_to_float",
        |a: i64, b: i64, flag: i32| -> Result<_, Error> {
            Ok(scalar(
                value(a, b)?
                    .to_float(round(flag)?)
                    .map(|n| n.to_bits() as i64),
            ))
        },
    )?;
    linker.func_wrap(
        ns,
        "decimal_to_int",
        |a: i64, b: i64, flag: i32| -> Result<_, Error> {
            Ok(scalar(value(a, b)?.to_int(round(flag)?)))
        },
    )?;
    linker.func_wrap(
        ns,
        "float_to_decimal",
        |bits: i64, flag: i32| -> Result<_, Error> {
            Ok(pair(Decimal::from_float(
                f64::from_bits(bits as u64),
                round(flag)?,
            )))
        },
    )?;
    Ok(())
}
