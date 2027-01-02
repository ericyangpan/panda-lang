//! Native SDK built once for the compiler's target. This crate shares the
//! embedded host's contracts. All entry points are private to generated code.
#![deny(unsafe_op_in_unsafe_fn)]
#![allow(dead_code)]

#[path = "support/codec.rs"]
mod codec;
#[path = "../../src/decimal.rs"]
mod decimal;
#[path = "../../src/input.rs"]
mod input;
#[path = "../../src/json.rs"]
mod json;
#[path = "../../src/numbers.rs"]
mod numbers;
#[path = "support/numeric.rs"]
mod numeric;
#[path = "../../src/standard.rs"]
mod standard;
#[path = "../../src/transport.rs"]
mod transport;

use input::{Grants, INPUT_LIMIT};
include!("../../src/native/grants.rs");

// Calls borrow up to four verified lanes and return at most two, followed
// by a status code. Reference lanes point at runtime.h buffers. Only array
// elements of type Int and String cross this interface. Inputs remain live
// and immutable until the caller receives its independently owned result.
unsafe extern "C" {
    #[cfg(windows)]
    fn p_binary_stdio();
    #[cfg(unix)]
    fn p_configure_adapter_pipes();
    fn p_view_data(buffer: *const u8) -> *const u8;
    fn p_text(bytes: *const u8, n: i64) -> *mut u8;
    fn p_retain(ptr: *mut u8);
    fn p_array(n: i64, strings: i64) -> *mut u8;
    fn p_put_int(array: *mut u8, i: i64, value: i64);
    fn p_put_string(array: *mut u8, i: i64, value: *mut u8);
}

struct Args<'a>(&'a [i64; 4]);

impl<'a> Args<'a> {
    // SAFETY: the SDK function and lane types are selected together by the
    // emitter. These views are valid only for the duration of this call.
    unsafe fn slice<T>(&self, word: i64) -> &'a [T] {
        let header = word as *const i64;
        // SAFETY: the two aligned words are the reference count and length.
        unsafe { std::slice::from_raw_parts(header.add(2).cast(), *header.add(1) as usize) }
    }

    fn bytes(&self, index: usize) -> &'a [u8] {
        // SAFETY: the view's base may belong to a different buffer. Its
        // length and lifetime are those of the argument, including slices.
        let header = self.0[index] as *const i64;
        unsafe { std::slice::from_raw_parts(p_view_data(header.cast()), *header.add(1) as usize) }
    }

    fn text(&self, index: usize) -> &'a str {
        std::str::from_utf8(self.bytes(index)).expect("verified UTF-8")
    }

    fn integers(&self) -> &'a [i64] {
        // SAFETY: the input is an Array[Int].
        unsafe { self.slice(self.0[0]) }
    }

    fn strings(&self, index: usize) -> impl Iterator<Item = &'a str> + '_ {
        // SAFETY: each element of an Array[String] owns a live UTF-8 buffer.
        unsafe { self.slice::<i64>(self.0[index]) }
            .iter()
            .map(|&word| std::str::from_utf8(unsafe { self.slice(word) }).expect("verified UTF-8"))
    }
}

fn text(s: &str) -> i64 {
    packed(s.as_bytes())
}

fn packed(bytes: &[u8]) -> i64 {
    // SAFETY: p_text copies n bytes into a new owned PBuf. String and
    // Buffer[Byte] have this same layout, only the former requires UTF-8.
    unsafe { p_text(bytes.as_ptr(), bytes.len() as i64) as i64 }
}

fn array(n: i64, strings: bool, mut item: impl FnMut() -> i64) -> i64 {
    // SAFETY: p_array allocates exactly n slots. Each initializer transfers
    // either an owned pointer or an integer, matching the declared layout.
    let values = unsafe { p_array(n, i64::from(strings)) };
    for i in 0..n {
        let value = item();
        if strings {
            unsafe { p_put_string(values, i, value as *mut u8) };
        } else {
            unsafe { p_put_int(values, i, value) };
        }
    }
    values as i64
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_configure() {
    // SAFETY: switch the standard streams before the program can write.
    #[cfg(windows)]
    unsafe {
        p_binary_stdio()
    };
    configure();
    #[cfg(unix)]
    if grants().allow_native.is_some() {
        // SAFETY: configure this standalone process once, before any adapter
        // threads exist. Executables without a process grant keep their defaults.
        unsafe { p_configure_adapter_pipes() };
    }
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_standard(id: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    use standard::Lane::*;
    let op = standard::OPS[id as usize];
    let contract = op.contract();
    let args = Args(args);
    let mut items = standard::Parts::default();
    let mut numbers = [0; 2];
    let mut texts = [""; 3];
    let mut used = 0;
    let mut bytes = &[][..];
    for (i, (lane, _)) in contract.inputs.iter().enumerate() {
        match lane {
            Int | Float => numbers[i] = args.0[i],
            Decimal => numbers.copy_from_slice(&args.0[..2]),
            Text => {
                texts[used] = args.text(i);
                used += 1;
            }
            Strings => args.strings(i).for_each(|s| items.push(s)),
            Bytes => bytes = args.bytes(i),
            Bool | Unit => unreachable!(),
        }
    }
    // The GUI entry never parses command-line grants.
    let grants = GRANTS.get_or_init(Grants::default);
    let response = match standard::invoke(op, grants, numbers, texts, &items, bytes) {
        Ok(response) => response,
        Err(status) => return i64::from(status),
    };
    out[0] = match contract.output {
        Strings => {
            let mut values = response.items.into_iter();
            array(values.len() as i64, true, || text(&values.next().unwrap()))
        }
        Text => text(response.text.as_deref().unwrap()),
        Decimal => {
            out[1] = response.high;
            response.number
        }
        _ => response.number,
    };
    0
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_stdin() -> *mut u8 {
    input::read_text(std::io::stdin().lock()).map_or(0, |s| text(&s)) as *mut u8
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_line(error: i64, _: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    match input::read_line(&mut std::io::stdin().lock()) {
        Ok(Some(line)) => out[0] = text(&line),
        Ok(None) => out[1] = 1,
        Err(_) => return error,
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_read(error: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    match grants().read_file(Args(args).text(0)) {
        Some(s) => {
            out[0] = text(&s);
            0
        }
        None => error,
    }
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_read_bytes(error: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    match grants().read_file_bytes(Args(args).text(0)) {
        Some(bytes) => {
            out[0] = packed(&bytes);
            0
        }
        None => error,
    }
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_network(error: i64, args: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    match grants().network(Args(args).text(0)) {
        Some(s) => {
            out[0] = text(&s);
            0
        }
        None => error,
    }
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_create(error: i64, args: &[i64; 4], _: &mut [i64; 2]) -> i64 {
    let args = Args(args);
    grants()
        .create_file(args.text(0), args.bytes(1))
        .map_or(error, |()| 0)
}
