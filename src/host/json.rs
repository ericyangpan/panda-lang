//! A codec instance belongs to exactly one loaded program. Pure tests use
//! the same codec without gaining any external resources.
use super::{Console, memory};
use crate::json::{OPS, State};
use std::sync::{Arc, Mutex};
use wasmi::{Caller, Error, Linker};

pub type Shared = Arc<Mutex<State>>;

pub fn link<R, W>(linker: &mut Linker<Option<Console<R, W>>>, state: Shared) -> Result<(), Error> {
    let outputs = state.clone();
    linker.func_wrap("panda.json", "next", move || {
        let mut outputs = outputs
            .lock()
            .map_err(|_| Error::new("JSON state unavailable"))?;
        let reply = outputs
            .next_element()
            .ok_or_else(|| Error::new("no JSON array element"))?;
        outputs.pending = reply.text;
        Ok::<_, Error>(reply.lo)
    })?;
    let inputs = state.clone();
    linker.func_wrap(
        "panda.json",
        "push",
        move |mut caller: Caller<'_, Option<Console<R, W>>>, n: i64, ptr: i32, len: i32| {
            super::generate::charge(caller.data_mut(), len.max(0) as usize)?;
            let data = memory(&caller)?.data(&caller);
            let text = if len == -1 {
                None
            } else {
                Some(
                    data.get(ptr as u32 as usize..)
                        .and_then(|s| s.get(..len as u32 as usize))
                        .and_then(|s| std::str::from_utf8(s).ok())
                        .ok_or_else(|| Error::new("invalid JSON item range"))?,
                )
            };
            inputs
                .lock()
                .map_err(|_| Error::new("JSON state unavailable"))?
                .push_element(n, text);
            Ok::<_, Error>(())
        },
    )?;
    let operations = state.clone();
    linker.func_wrap(
        "panda.json",
        "invoke",
        move |mut caller: Caller<'_, Option<Console<R, W>>>,
              op: i32,
              lo: i64,
              hi: i64,
              a: i32,
              b: i32,
              c: i32,
              d: i32| {
            super::generate::charge(
                caller.data_mut(),
                (b as u32 as usize).saturating_add(d as u32 as usize),
            )?;
            let &op = OPS
                .get((op as u32).wrapping_sub(1) as usize)
                .ok_or_else(|| Error::new("unknown JSON operation"))?;
            let data = memory(&caller)?.data(&caller);
            let text = |ptr: i32, len: i32| {
                data.get(ptr as u32 as usize..)
                    .and_then(|s| s.get(..len as u32 as usize))
                    .and_then(|s| std::str::from_utf8(s).ok())
                    .ok_or_else(|| Error::new("invalid Panda JSON input range"))
            };
            let mut state = operations
                .lock()
                .map_err(|_| Error::new("JSON state unavailable"))?;
            let reply = state.invoke(op, lo, hi, text(a, b)?, text(c, d)?);
            state.pending = reply.text;
            Ok::<_, Error>((reply.lo, reply.hi, reply.status))
        },
    )?;
    linker.func_wrap(
        "panda.json",
        "copy",
        move |mut caller: Caller<'_, Option<Console<R, W>>>, ptr: i32, len: i32| {
            let text = state
                .lock()
                .map_err(|_| Error::new("JSON state unavailable"))?
                .pending
                .take()
                .filter(|s| s.len() == len as u32 as usize)
                .ok_or_else(|| Error::new("no matching JSON output"))?;
            memory(&caller)?
                .write(&mut caller, ptr as u32 as usize, text.as_bytes())
                .map_err(|_| Error::new("JSON output outside Panda memory"))
        },
    )?;
    Ok(())
}
