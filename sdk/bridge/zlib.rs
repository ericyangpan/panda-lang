//! Standalone SDK crate used only when a native build references zlib.
//! No foreign pointer, uninitialized allocation or status integer escapes.
#![deny(unsafe_op_in_unsafe_fn)]
use std::ffi::c_int;
const MAX_BYTES: usize = 16 * 1024 * 1024;

unsafe extern "C" {
    fn panda_zlib_bound(length: usize) -> usize;
    fn panda_zlib_convert(
        operation: c_int,
        input: *const u8,
        length: usize,
        level: c_int,
        output: *mut u8,
        capacity: usize,
        written: *mut usize,
    ) -> c_int;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidLevel,
    InvalidLength,
    OutputTooSmall,
    InvalidData,
    LibraryFailure,
}

fn checked_length(n: usize) -> Result<usize, Error> {
    (n <= MAX_BYTES).then_some(n).ok_or(Error::InvalidLength)
}

pub fn compress(data: &[u8], level: i64) -> Result<Vec<u8>, Error> {
    if !(-1..=9).contains(&level) {
        return Err(Error::InvalidLevel);
    }
    let n = checked_length(data.len())?;
    // SAFETY: The bridge consumes a checked size_t by value.
    let bound = unsafe { panda_zlib_bound(n) };
    if bound == 0 || bound < n {
        return Err(Error::LibraryFailure);
    }
    convert(data, checked_length(bound)?, Some(level as c_int))
}

pub fn decompress(data: &[u8], capacity: i64) -> Result<Vec<u8>, Error> {
    checked_length(data.len())?;
    let n = usize::try_from(capacity).map_err(|_| Error::InvalidLength)?;
    convert(data, checked_length(n)?, None)
}

fn convert(data: &[u8], limit: usize, level: Option<c_int>) -> Result<Vec<u8>, Error> {
    let input = if data.is_empty() { &[0u8] } else { data };
    // A single scratch byte permits an empty stream at capacity zero and
    // distinguishes it from an undersized destination.
    let mut output = vec![0; limit.max(1)];
    let mut written = 0;
    // SAFETY: The checked bridge is linked with this crate. It borrows the
    // input for this call, writes at most output.len() bytes, retains neither
    // pointer, and has no other access to the result or written length.
    let status = unsafe {
        panda_zlib_convert(
            i32::from(level.is_none()),
            input.as_ptr(),
            data.len(),
            level.unwrap_or(0),
            output.as_mut_ptr(),
            output.len(),
            &mut written,
        )
    };
    commit(output, status, written, limit)
}

fn commit(
    mut output: Vec<u8>,
    status: c_int,
    written: usize,
    limit: usize,
) -> Result<Vec<u8>, Error> {
    match status {
        0 if written > output.len() => Err(Error::LibraryFailure),
        0 if written > limit => Err(Error::OutputTooSmall),
        0 => {
            output.truncate(written);
            Ok(output)
        }
        1 => Err(Error::OutputTooSmall),
        2 => Err(Error::InvalidData),
        _ => Err(Error::LibraryFailure),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_partial_or_inconsistent_native_writes() {
        let mut buf = vec![0; 16];
        buf[..3].copy_from_slice(b"bad");
        assert_eq!(commit(buf.clone(), 1, 3, 16), Err(Error::OutputTooSmall));
        assert_eq!(commit(buf.clone(), 0, 17, 16), Err(Error::LibraryFailure));
        assert_eq!(commit(buf, 99, 3, 16), Err(Error::LibraryFailure));
        assert_eq!(commit(vec![65, 0, 42], 0, 2, 3).unwrap(), [65, 0]);
    }
    #[test]
    fn stream_boundaries_are_exact() {
        let mut compressed = compress(b"abcd", 9).unwrap();
        assert_eq!(decompress(&compressed, 4).unwrap(), b"abcd");
        assert_eq!(decompress(&compressed, 3), Err(Error::OutputTooSmall));
        compressed.push(0);
        assert_eq!(decompress(&compressed, 5), Err(Error::InvalidData));
        assert_eq!(decompress(&[], 5), Err(Error::InvalidData));
        assert_eq!(checked_length(MAX_BYTES).unwrap(), MAX_BYTES);
        assert_eq!(checked_length(usize::MAX), Err(Error::InvalidLength));
    }
}
