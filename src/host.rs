//! Minimal console host for Panda modules.

use std::{collections::BTreeMap, io::Write};
use wasmi::{Caller, Engine, Error, Linker, Module, Store};

/// Validate and run a trusted Panda module. The host provides only integer
/// printing. Resource use is unbounded, including the number of output lines.
pub fn execute<W: Write>(bytes: &[u8], output: W) -> Result<(), Error> {
    run(bytes, output, false).map(|_| ())
}

/// Run an instrumented module, returning the collection counters after exit.
pub fn execute_profiled<W: Write>(bytes: &[u8], output: W) -> Result<BTreeMap<String, u64>, Error> {
    run(bytes, output, true)
}

fn run<W: Write>(bytes: &[u8], output: W, profile: bool) -> Result<BTreeMap<String, u64>, Error> {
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
        .call(&mut store, ())?;
    let mut counters = BTreeMap::new();
    if profile {
        for &name in crate::wasm::COUNTERS {
            let value = instance
                .get_global(&store, name)
                .and_then(|global| global.get(&store).i64())
                .ok_or_else(|| Error::new(format!("missing profile counter '{name}'")))?;
            counters.insert(name.to_string(), value as u64);
        }
    }
    Ok(counters)
}
