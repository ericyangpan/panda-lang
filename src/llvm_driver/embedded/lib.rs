//! The only FFI boundary between the compiler and the in-process LLVM libraries.
//! The compiler supplies the IR, arguments and private output paths.
use std::{
    ffi::{CString, OsStr, OsString, c_char, c_int},
    io,
    path::Path,
    sync::{Mutex, MutexGuard},
};

unsafe extern "C" {
    fn panda_assemble(
        ir: *const c_char,
        destination: *const c_char,
        error: *mut u8,
        capacity: usize,
    ) -> c_int;
    fn panda_link(
        argc: usize,
        argv: *const *const c_char,
        error: *mut u8,
        capacity: usize,
    ) -> c_int;
}

fn argument(value: &OsStr) -> io::Result<CString> {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        value.as_bytes()
    };
    #[cfg(not(unix))]
    let bytes = value
        .to_str()
        .ok_or_else(|| io::Error::other("LLVM requires a Unicode path on this platform"))?
        .as_bytes();
    CString::new(bytes).map_err(io::Error::other)
}

fn result(status: c_int, diagnostic: &[u8]) -> io::Result<()> {
    if status == 0 {
        return Ok(());
    }
    let end = diagnostic
        .iter()
        .position(|b| *b == 0)
        .unwrap_or(diagnostic.len());
    let detail = String::from_utf8_lossy(&diagnostic[..end]);
    Err(io::Error::other(format!(
        "native build failed (embedded LLVM): {}",
        detail.trim()
    )))
}

// LLVM target registration and LLD both use process-wide state. Serialize
// both entry points, including the first assembly, against concurrent links.
fn acquire() -> io::Result<MutexGuard<'static, bool>> {
    static READY: Mutex<bool> = Mutex::new(true);
    let ready = READY
        .lock()
        .map_err(|_| io::Error::other("LLVM unavailable"))?;
    if !*ready {
        return Err(io::Error::other(
            "LLVM cannot be reused after a fatal error",
        ));
    }
    Ok(ready)
}

/// Parse and verify the compiler's IR, then write a bitcode object for LLD.
pub fn assemble(ir: &str, destination: &Path) -> io::Result<()> {
    let _guard = acquire()?;
    let ir = CString::new(ir).map_err(io::Error::other)?;
    let file = argument(destination.as_os_str())?;
    let mut diagnostic = [0; 8192];
    // SAFETY: Both C strings and the writable error buffer live through the
    // synchronous call. The bridge retains no pointers and respects capacity.
    let status = unsafe {
        panda_assemble(
            ir.as_ptr(),
            file.as_ptr(),
            diagnostic.as_mut_ptr(),
            diagnostic.len(),
        )
    };
    result(status, &diagnostic)
}

pub struct Linker(Vec<OsString>);

impl Linker {
    pub fn new(name: &str) -> Self {
        Self(vec![name.into()])
    }

    pub fn arg(&mut self, value: impl AsRef<OsStr>) -> &mut Self {
        self.0.push(value.as_ref().to_owned());
        self
    }

    pub fn args(&mut self, values: impl IntoIterator<Item = impl AsRef<OsStr>>) -> &mut Self {
        for value in values {
            self.arg(value);
        }
        self
    }

    pub fn run(&self) -> io::Result<()> {
        let mut ready = acquire()?;
        let args = self
            .0
            .iter()
            .map(|arg| argument(arg))
            .collect::<io::Result<Vec<_>>>()?;
        let mut pointers: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
        pointers.push(std::ptr::null());
        let mut diagnostic = [0; 8192];
        // SAFETY: Each pointer addresses a live, terminated CString. The
        // pointer array has argc entries and a final null sentinel. The
        // synchronous C++ driver copies diagnostics within the given bound.
        let status = unsafe {
            panda_link(
                args.len(),
                pointers.as_ptr(),
                diagnostic.as_mut_ptr(),
                diagnostic.len(),
            )
        };
        *ready = status >= 0;
        result(status, &diagnostic)
    }
}
