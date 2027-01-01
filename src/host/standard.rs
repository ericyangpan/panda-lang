//! UTF-8 transfers are scoped to one invocation, including isolated tests.
//! Library code never sees host pointers or ambient process arguments.
use super::{Console, generate::charge, memory};
use crate::{
    Grants,
    standard::{Lane, OPS, Op, Parts, invoke, parse_decimal},
};
use std::sync::{Arc, Mutex};
use wasmi::{Caller, Error, Linker};

#[derive(Default)]
struct State {
    parts: Parts,
    text: Option<String>,
    items: std::vec::IntoIter<String>,
}

fn invalid() -> Error {
    Error::new("invalid standard library transfer")
}
fn bytes(data: &[u8], ptr: i32, len: i32) -> Result<&[u8], Error> {
    data.get(ptr as u32 as usize..)
        .and_then(|s| s.get(..len as u32 as usize))
        .ok_or_else(invalid)
}
fn text(data: &[u8], ptr: i32, len: i32) -> Result<&str, Error> {
    std::str::from_utf8(bytes(data, ptr, len)?).map_err(|_| invalid())
}

pub(super) fn link<R, W>(linker: &mut Linker<Option<Console<R, W>>>) -> Result<(), Error> {
    let state = Arc::new(Mutex::new(State::default()));
    let inputs = state.clone();
    linker.func_wrap(
        "panda.std",
        "push",
        move |mut caller: Caller<'_, Option<Console<R, W>>>, _: i64, ptr: i32, len: i32| {
            charge(caller.data_mut(), len as u32 as usize)?;
            let s = text(memory(&caller)?.data(&caller), ptr, len)?;
            inputs.lock().map_err(|_| invalid())?.parts.push(s);
            Ok::<_, Error>(())
        },
    )?;
    let outputs = state.clone();
    linker.func_wrap("panda.std", "next", move || {
        let mut s = outputs.lock().map_err(|_| invalid())?;
        let item = s.items.next().ok_or_else(invalid)?;
        let len = item.len() as i64;
        s.text = Some(item);
        Ok::<_, Error>(len)
    })?;
    let pending = state.clone();
    linker.func_wrap(
        "panda.std",
        "copy",
        move |mut caller: Caller<'_, Option<Console<R, W>>>, ptr: i32, len: i32| {
            let value = pending
                .lock()
                .map_err(|_| invalid())?
                .text
                .take()
                .filter(|s| s.len() == len as u32 as usize)
                .ok_or_else(invalid)?;
            memory(&caller)?
                .write(&mut caller, ptr as u32 as usize, value.as_bytes())
                .map_err(|_| invalid())
        },
    )?;
    for &op in OPS {
        let state = state.clone();
        let contract = op.contract();
        if op == Op::ParseDecimal {
            linker.func_wrap(
                "panda.std",
                contract.name,
                |mut caller: Caller<'_, Option<Console<R, W>>>, p: i32, n: i32| {
                    charge(caller.data_mut(), n as u32 as usize)?;
                    let input = text(memory(&caller)?.data(&caller), p, n)?;
                    Ok::<_, Error>(match parse_decimal(input) {
                        Ok(value) => (value.number, value.high, 0),
                        Err(e) => (0, 0, e),
                    })
                },
            )?;
            continue;
        }
        linker.func_wrap(
            "panda.std",
            contract.name,
            move |mut caller: Caller<'_, Option<Console<R, W>>>,
                  a: i64,
                  b: i64,
                  p: i32,
                  n: i32,
                  q: i32,
                  m: i32,
                  r: i32,
                  k: i32| {
                for len in [n, m, k] {
                    charge(caller.data_mut(), len as u32 as usize)?;
                }
                let data = if op.uses_memory() {
                    memory(&caller)?.data(&caller)
                } else {
                    &[]
                };
                let mut state = state.lock().map_err(|_| invalid())?;
                let parts = std::mem::take(&mut state.parts);
                let empty = Grants::default();
                let grants = if contract.effect.is_none() {
                    &empty
                } else {
                    &caller
                        .data()
                        .as_ref()
                        .filter(|s| s.generation.is_none())
                        .ok_or_else(|| {
                            Error::new("standard effect unavailable in this execution context")
                        })?
                        .grants
                };
                // A byte view can contain invalid UTF-8. Its decoder owns
                // the recoverable failure, while bad pointers still trap.
                let (first, raw) = if matches!(contract.inputs.first(), Some((Lane::Bytes, _))) {
                    ("", bytes(data, p, n)?)
                } else {
                    (text(data, p, n)?, &[][..])
                };
                let out = invoke(
                    op,
                    grants,
                    [a, b],
                    [first, text(data, q, m)?, text(data, r, k)?],
                    &parts,
                    raw,
                );
                match out {
                    Err(code) if contract.failure == Some(code) => Ok((0_i64, code)),
                    Err(_) => Err(invalid()),
                    Ok(result) => {
                        if let Some(s) = &result.text {
                            charge(caller.data_mut(), s.len())?;
                        }
                        for s in &result.items {
                            charge(caller.data_mut(), s.len())?;
                        }
                        state.text = result.text;
                        state.items = result.items.into_iter();
                        Ok((result.number, 0))
                    }
                }
            },
        )?;
    }
    Ok(())
}
