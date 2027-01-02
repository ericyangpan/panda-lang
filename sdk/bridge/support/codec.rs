use super::{Args, array, json, p_retain, text};
use std::cell::RefCell;

thread_local! {
    static CODEC: RefCell<json::State> = RefCell::new(json::State::default());
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_json_report(name: *const u8, tag: i64) {
    super::console::flush();
    let args = [name as i64, 0, 0, 0];
    let name = Args(&args).text(0);
    CODEC.with(|state| eprintln!("main failed: {}", state.borrow().describe(tag as i32, name)));
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_json(id: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let op = json::OPS[id as usize - 1];
    CODEC.with(|state| invoke(&mut state.borrow_mut(), op, Args(args), out))
}

fn invoke(state: &mut json::State, op: json::Op, args: Args<'_>, out: &mut [i64; 2]) -> i64 {
    use json::Lane::*;
    let (mut lo, mut hi) = (0, 0);
    let mut strings = ["", ""];
    let mut used = 0;
    for (i, lane) in op.inputs().iter().enumerate() {
        match lane {
            Text => {
                strings[used] = args.text(i);
                used += 1;
            }
            IntArray => {
                for &value in args.integers() {
                    state.push_element(value, None);
                    lo += 1;
                }
            }
            TextArray => {
                let raw = i64::from(matches!(
                    op,
                    json::Op::EncodeItems | json::Op::EncodeEntries
                ));
                for value in args.strings(i) {
                    state.push_element(raw, Some(value));
                    lo += 1;
                }
            }
            Index => hi = args.0[i],
            Decimal => (lo, hi) = (args.0[0], args.0[1]),
            Int | Float | Bool | DecodeError | EncodeError => lo = args.0[i],
            Unit => unreachable!(),
        }
    }
    if op.preserves_input() {
        lo = json::KEEP_INPUT;
    }
    let reply = state.invoke(op, lo, hi, strings[0], strings[1]);
    if reply.status != 0 {
        return i64::from(reply.status);
    }
    out[0] = match op.output() {
        Text if op.preserves_input() => {
            // SAFETY: this operation returns the original borrowed input.
            unsafe { p_retain(args.0[0] as *mut u8) };
            args.0[0]
        }
        Text => text(reply.text.as_deref().unwrap()),
        TextArray => array(reply.lo, true, || {
            text(&state.next_element().unwrap().text.unwrap())
        }),
        IntArray => array(reply.lo, false, || state.next_element().unwrap().lo),
        Decimal => {
            out[1] = reply.hi;
            reply.lo
        }
        _ => reply.lo,
    };
    0
}
