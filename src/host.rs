//! Minimal console host for Panda modules.

use serde_json::{Value, json};
use std::{collections::BTreeMap, io::Write};
use wasmi::{Caller, Engine, Error, Linker, Module, Store};

/// Validate and run a trusted Panda module. Resource use is unbounded,
/// including the number of output lines.
pub fn execute<W: Write>(bytes: &[u8], output: W) -> Result<(), Error> {
    run(bytes, output, false, &mut []).map(|_| ())
}

/// Run an instrumented module, returning the collection counters after exit.
pub fn execute_profiled<W: Write>(bytes: &[u8], output: W) -> Result<BTreeMap<String, u64>, Error> {
    run(bytes, output, true, &mut [])
}

/// Validated Wasm and its source map. A trace is consumed by one run.
pub struct MemoryTrace {
    bytes: Vec<u8>,
    sites: Vec<Value>,
    last_use: bool,
}

impl MemoryTrace {
    pub(crate) fn new(
        module: &crate::ir::Module,
        last_use: bool,
        location: impl Fn(crate::Span) -> Value,
    ) -> Result<Self, crate::Diagnostic> {
        let mut sites = vec![];
        let bytes = crate::validate(crate::wasm::instrument(module, &mut sites))?;
        let sites = sites
            .into_iter()
            .map(|(span, operation)| json!({"operation":operation,"location":location(span)}))
            .collect();
        Ok(Self {
            bytes,
            sites,
            last_use,
        })
    }

    pub fn execute<W: Write>(mut self, output: W) -> Result<Value, Error> {
        let totals = run(&self.bytes, output, true, &mut self.sites)?;
        Ok(json!({"version":1,"lastUse":self.last_use,"memory":totals,"sites":self.sites}))
    }
}

fn run<W: Write>(
    bytes: &[u8],
    output: W,
    profile: bool,
    sites: &mut [Value],
) -> Result<BTreeMap<String, u64>, Error> {
    let engine = Engine::default();
    let module = Module::new(&engine, bytes)?;
    let mut store = Store::new(&engine, output);
    let mut linker = Linker::new(&engine);
    linker.func_wrap("panda", "print", |mut caller: Caller<'_, W>, value: i64| {
        writeln!(caller.data_mut(), "{value}")
            .map_err(|e| Error::new(format!("console output: {e}")))
    })?;
    linker.func_wrap(
        "panda",
        "print_text",
        |mut caller: Caller<'_, W>, offset: i32, length: i32| {
            let memory = caller
                .get_export("memory")
                .and_then(|e| e.into_memory())
                .ok_or_else(|| Error::new("missing Panda memory"))?;
            let (data, output) = memory.data_and_store_mut(&mut caller);
            let text = data
                .get(offset as u32 as usize..)
                .and_then(|s| s.get(..length as u32 as usize))
                .ok_or_else(|| Error::new("text outside Panda memory"))?;
            std::str::from_utf8(text).map_err(|_| Error::new("invalid UTF-8 from Panda"))?;
            output
                .write_all(text)
                .and_then(|()| output.write_all(b"\n"))
                .map_err(|e| Error::new(format!("console output: {e}")))
        },
    )?;
    let instance = linker
        .instantiate(&mut store, &module)?
        .ensure_no_start(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&store, "_start")?
        .call(&mut store, ())?;
    let mut counters = BTreeMap::new();
    if profile {
        let read = |name: &str| -> Result<u64, Error> {
            let value = instance
                .get_global(&store, name)
                .and_then(|global| global.get(&store).i64())
                .ok_or_else(|| Error::new(format!("missing profile counter '{name}'")))?;
            Ok(value as u64)
        };
        for &name in crate::wasm::COUNTERS {
            counters.insert(name.to_string(), read(name)?);
        }
        for (index, site) in sites.iter_mut().enumerate() {
            for name in crate::wasm::site_counters() {
                site[name] = json!(read(&format!("site{index}.{name}"))?);
            }
        }
    }
    Ok(counters)
}
