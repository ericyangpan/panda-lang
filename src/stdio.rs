//! Buffer only the CLI's program streams. Embedders supply their own writers.
use std::{
    cell::RefCell,
    io::{self, BufWriter, IsTerminal, Read, Write},
};

pub(super) struct Console {
    output: RefCell<BufWriter<io::StdoutLock<'static>>>,
}

impl Console {
    pub(super) fn new() -> Self {
        let output = io::stdout().lock();
        // Terminals already flush each newline via StdoutLock.
        let capacity = if output.is_terminal() { 0 } else { 64 * 1024 };
        Self {
            output: RefCell::new(BufWriter::with_capacity(capacity, output)),
        }
    }
}

impl Read for &Console {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // The Wasm host calls this only when its shared input buffer needs
        // more bytes. A producer may be waiting for the previous reply.
        self.flush()?;
        io::stdin().read(buf)
    }
}

impl Write for &Console {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.borrow_mut().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.borrow_mut().flush()
    }
}
