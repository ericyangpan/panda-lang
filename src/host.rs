//! Minimal console host for Panda modules.

use std::io::Write;
use wasmi::{Caller, Engine, Error, Linker, Module, Store};

/// Validate and run a trusted Panda module. The host provides only integer
/// printing. Resource use is unbounded, including the number of output lines.
pub fn execute<W: Write>(bytes: &[u8], output: W) -> Result<(), Error> {
    let engine = Engine::default();
    let module = Module::new(&engine, bytes)?;
    let mut store = Store::new(&engine, output);
    let mut linker = Linker::new(&engine);
    linker.func_wrap("panda", "print", |mut caller: Caller<'_, W>, value: i64| {
        writeln!(caller.data_mut(), "{value}")
            .map_err(|e| Error::new(format!("console output: {e}")))
    })?;
    let instance = linker
        .instantiate(&mut store, &module)?
        .ensure_no_start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_start")?
        .call(&mut store, ())
}
