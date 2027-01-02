//! One cursor for both Console reads. Flush on a real refill so a peer
//! waiting for our reply never has to close its end of the pipe first.
use super::{input, text};
use std::{
    io::{self, BufRead, BufReader, Read},
    sync::{LazyLock, Mutex},
};

unsafe extern "C" {
    fn p_flush_stdout();
}

pub(super) fn flush() {
    // SAFETY: stdout is configured once by the standalone entry point.
    unsafe { p_flush_stdout() }
}

struct Input;

impl Read for Input {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        flush();
        io::stdin().read(bytes)
    }
}

const CAPACITY: usize = 64 * 1024;
static STDIN: LazyLock<Mutex<BufReader<Input>>> =
    LazyLock::new(|| Mutex::new(BufReader::with_capacity(CAPACITY, Input)));

#[unsafe(no_mangle)]
extern "C" fn p_sdk_stdin() -> *mut u8 {
    input::read_text(&mut *STDIN.lock().unwrap()).map_or(0, |s| text(&s)) as *mut u8
}

#[unsafe(no_mangle)]
extern "C" fn p_sdk_line(error: i64, _: &[i64; 4], out: &mut [i64; 2]) -> i64 {
    let mut reader = STDIN.lock().unwrap();
    // A complete buffered line fits the input limit. Copy validated bytes
    // directly into the owned Panda string, without a temporary allocation.
    const { assert!(CAPACITY <= input::INPUT_LIMIT) };
    let bytes = reader.buffer();
    if let Some(end) = bytes.iter().position(|&b| b == b'\n') {
        let line = &bytes[..end];
        let value = std::str::from_utf8(line.strip_suffix(b"\r").unwrap_or(line)).map(text);
        reader.consume(end + 1);
        match value {
            Ok(ptr) => out[0] = ptr,
            Err(_) => return error,
        }
    } else {
        match input::read_line(&mut *reader) {
            Ok(Some(line)) => out[0] = text(&line),
            Ok(None) => out[1] = 1,
            Err(_) => return error,
        }
    }
    0
}
