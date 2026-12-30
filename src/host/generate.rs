//! A build invocation has no ambient Console, filesystem or network. Its
//! only imports with observable effects use a snapshot and a private buffer.
use super::{Console, Error, Grants, Write, io, run};
use wasmi::{StoreLimits, StoreLimitsBuilder};

pub(super) const FUEL: u64 = 5_000_000;
const OUTPUT: usize = 256 * 1024;
const MEMORY: usize = 16 * 1024 * 1024;

pub(super) struct Generation {
    pub limits: StoreLimits,
    name: String,
    text: String,
    remaining: usize,
}

impl Generation {
    pub fn read(&mut self, arg: &str) -> Result<String, Error> {
        if arg != self.name {
            return Err(Error::new(
                "generator attempted to read an undeclared input",
            ));
        }
        self.charge(self.text.len())?;
        Ok(self.text.clone())
    }

    fn charge(&mut self, n: usize) -> Result<(), Error> {
        self.remaining = self
            .remaining
            .checked_sub(n.saturating_add(1))
            .ok_or_else(|| Error::new("generator host data budget exceeded"))?;
        Ok(())
    }
}

// Wasm fuel alone does not cover work performed by the JSON host.
pub(super) fn charge<R, W>(state: &mut Option<Console<R, W>>, n: usize) -> Result<(), Error> {
    if let Some(worker) = state.as_mut().and_then(|c| c.worker.as_mut()) {
        worker.charge(n)?;
    }
    if let Some(g) = state.as_mut().and_then(|c| c.generation.as_mut()) {
        g.charge(n)?;
    }
    Ok(())
}

#[derive(Default)]
struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > OUTPUT - self.0.len() {
            return Err(io::Error::other("generator output exceeds 256 KiB"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn execute(bytes: &[u8], name: &str, text: &str) -> Result<String, Error> {
    let generation = Generation {
        limits: StoreLimitsBuilder::new()
            .memories(1)
            .memory_size(MEMORY)
            .trap_on_grow_failure(true)
            .build(),
        name: name.into(),
        text: text.into(),
        remaining: 8 * 1024 * 1024,
    };
    let mut output = Output::default();
    run(
        bytes,
        io::empty(),
        &mut output,
        Grants::default(),
        false,
        &mut [],
        Some(generation),
    )?;
    String::from_utf8(output.0).map_err(|_| Error::new("expected UTF-8 generator output"))
}
