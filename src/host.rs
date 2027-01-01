//! Wasm host with explicit per-invocation grants.
use crate::{Grants, ir::Host};

mod decimal;
pub(crate) mod generate;
mod json;
mod standard;
mod worker;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
};
use wasmi::{Caller, Engine, Error, Linker, Module, Store};
pub use worker::{Batch, HttpService, WorkerHost};

/// The entry returned a declared failure. Traps and host protocol errors
/// remain separate, even when they occur in a fallible entry.
#[derive(Debug)]
pub struct EntryFailure(pub String);

impl std::fmt::Display for EntryFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "main failed: {}", self.0)
    }
}
impl wasmi::core::HostError for EntryFailure {}

/// Validate and run a trusted Panda module. Resource use is unbounded,
/// including the number of output lines.
pub fn execute<W: Write>(bytes: &[u8], output: W) -> Result<(), Error> {
    execute_with_input(bytes, io::empty(), output)
}

/// Run with a caller-supplied byte stream. The host reads lazily, only
/// when the program invokes read_stdin or std.io.read_line.
pub fn execute_with_input(bytes: &[u8], input: impl Read, output: impl Write) -> Result<(), Error> {
    execute_with_grants(bytes, input, output, Grants::default())
}

/// Grant individual resources to one trusted program invocation.
pub fn execute_with_grants(
    bytes: &[u8],
    input: impl Read,
    output: impl Write,
    grants: Grants,
) -> Result<(), Error> {
    run(bytes, input, output, grants, false, &mut [], None).map(|_| ())
}

/// Run an instrumented module, returning the collection counters after exit.
pub fn execute_profiled<W: Write>(bytes: &[u8], output: W) -> Result<BTreeMap<String, u64>, Error> {
    run(
        bytes,
        io::empty(),
        output,
        Grants::default(),
        true,
        &mut [],
        None,
    )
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
        module.require_entry()?;
        module.require_wasm()?;
        let mut sites = vec![];
        let bytes = crate::stack::run(module.deep, || {
            crate::validate(crate::wasm::instrument(module, &mut sites))
        })?;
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

    pub fn execute<W: Write>(self, output: W) -> Result<Value, Error> {
        self.execute_with_input(io::empty(), output)
    }

    pub fn execute_with_input(self, input: impl Read, output: impl Write) -> Result<Value, Error> {
        self.execute_with_grants(input, output, Grants::default())
    }

    pub fn execute_with_grants(
        mut self,
        input: impl Read,
        output: impl Write,
        grants: Grants,
    ) -> Result<Value, Error> {
        let totals = run(
            &self.bytes,
            input,
            output,
            grants,
            true,
            &mut self.sites,
            None,
        )?;
        Ok(json!({"version":1,"lastUse":self.last_use,"memory":totals,"sites":self.sites}))
    }
}

pub(crate) struct Console<R, W> {
    input: R,
    output: W,
    pending: Option<Vec<u8>>,
    grants: Grants,
    generation: Option<generate::Generation>,
    worker: Option<worker::Limits>,
}

fn console<R, W>(state: &mut Option<Console<R, W>>) -> Result<&mut Console<R, W>, Error> {
    state
        .as_mut()
        .ok_or_else(|| Error::new("unexpected Console effect in a pure test"))
}

fn memory<T>(caller: &Caller<'_, T>) -> Result<wasmi::Memory, Error> {
    caller
        .get_export("memory")
        .and_then(|e| e.into_memory())
        .ok_or_else(|| Error::new("missing Panda memory"))
}

pub(crate) fn linker<R: io::BufRead, W: Write>(
    engine: &Engine,
    codec: json::Shared,
) -> Result<Linker<Option<Console<R, W>>>, Error> {
    let mut linker = Linker::new(engine);
    decimal::link(&mut linker)?;
    json::link(&mut linker, codec)?;
    standard::link(&mut linker)?;
    linker.func_wrap(
        "panda",
        "print_decimal",
        |mut caller: Caller<'_, Option<Console<R, W>>>, lo: i64, hi: i64| {
            let n = crate::decimal::Decimal::unpack(lo, hi)
                .ok_or_else(|| Error::new("invalid Decimal lanes"))?;
            writeln!(console(caller.data_mut())?.output, "{n}")
                .map_err(|e| Error::new(format!("console output: {e}")))
        },
    )?;
    linker.func_wrap(
        "panda",
        "print",
        |mut caller: Caller<'_, Option<Console<R, W>>>, value: i64| {
            writeln!(console(caller.data_mut())?.output, "{value}")
                .map_err(|e| Error::new(format!("console output: {e}")))
        },
    )?;
    linker.func_wrap(
        "panda",
        "print_float",
        |mut caller: Caller<'_, Option<Console<R, W>>>, bits: i64| {
            writeln!(
                console(caller.data_mut())?.output,
                "{}",
                crate::numbers::float_text(f64::from_bits(bits as u64))
            )
            .map_err(|e| Error::new(format!("console output: {e}")))
        },
    )?;
    linker.func_wrap(
        "panda",
        "print_text",
        |mut caller: Caller<'_, Option<Console<R, W>>>, offset: i32, length: i32| {
            let (data, state) = memory(&caller)?.data_and_store_mut(&mut caller);
            let text = data
                .get(offset as u32 as usize..)
                .and_then(|s| s.get(..length as u32 as usize))
                .ok_or_else(|| Error::new("text outside Panda memory"))?;
            std::str::from_utf8(text).map_err(|_| Error::new("invalid UTF-8 from Panda"))?;
            let output = &mut console(state)?.output;
            output
                .write_all(text)
                .and_then(|()| output.write_all(b"\n"))
                .map_err(|e| Error::new(format!("console output: {e}")))
        },
    )?;
    linker.func_wrap(
        "panda",
        "stdin_line_size",
        |mut caller: Caller<'_, Option<Console<R, W>>>| {
            let state = console(caller.data_mut())?;
            if state.generation.is_some() {
                return Err(Error::new("generator has no stdin"));
            }
            state.pending = None;
            Ok(match crate::input::read_line(&mut state.input) {
                Ok(Some(line)) => {
                    let size = line.len() as i32;
                    state.pending = Some(line.into_bytes());
                    size
                }
                Ok(None) => -2,
                Err(_) => -1,
            })
        },
    )?;
    linker.func_wrap(
        "panda",
        "stdin_size",
        |mut caller: Caller<'_, Option<Console<R, W>>>| {
            let state = console(caller.data_mut())?;
            if state.generation.is_some() {
                return Err(Error::new("generator has no stdin"));
            }
            state.pending = crate::input::read_text(&mut state.input).map(String::into_bytes);
            Ok::<_, Error>(state.pending.as_ref().map_or(-1, |s| s.len() as i32))
        },
    )?;
    linker.func_wrap(
        "panda",
        "file_create",
        |mut caller: Caller<'_, Option<Console<R, W>>>,
         path: i32,
         size: i32,
         offset: i32,
         length: i32| {
            let (data, state) = memory(&caller)?.data_and_store_mut(&mut caller);
            let state = console(state)?;
            if state.generation.is_some() {
                return Err(Error::new("generator has no file creation access"));
            }
            let view = |ptr: i32, len: i32| {
                data.get(ptr as u32 as usize..)
                    .and_then(|s| s.get(..len as u32 as usize))
                    .ok_or_else(|| Error::new("file argument outside Panda memory"))
            };
            let requested = std::str::from_utf8(view(path, size)?)
                .map_err(|_| Error::new("invalid Panda file path"))?;
            let result = state.grants.create_file(requested, view(offset, length)?);
            Ok::<_, Error>(i32::from(result.is_none()))
        },
    )?;
    for (name, host) in [
        ("file_read", Host::ReadFile),
        ("file_read_bytes", Host::ReadFileBytes),
        ("network_request", Host::NetworkRequest),
    ] {
        linker.func_wrap(
            "panda",
            name,
            move |mut caller: Caller<'_, Option<Console<R, W>>>, offset: i32, length: i32| {
                let (data, state) = memory(&caller)?.data_and_store_mut(&mut caller);
                let arg = data
                    .get(offset as u32 as usize..)
                    .and_then(|s| s.get(..length as u32 as usize))
                    .and_then(|s| std::str::from_utf8(s).ok())
                    .ok_or_else(|| Error::new("invalid Panda request text"))?;
                let state = console(state)?;
                state.pending = if let Some(g) = &mut state.generation {
                    if host == Host::NetworkRequest {
                        return Err(Error::new("generator has no network access"));
                    }
                    Some(g.read(arg)?.into_bytes())
                } else if host == Host::ReadFileBytes {
                    state.grants.read_file_bytes(arg)
                } else if host == Host::ReadFile {
                    state.grants.read_file(arg).map(String::into_bytes)
                } else {
                    state.grants.network(arg).map(String::into_bytes)
                };
                Ok::<_, Error>(state.pending.as_ref().map_or(-1, |s| s.len() as i32))
            },
        )?;
    }
    for copy in ["stdin_copy", "text_copy", "bytes_copy"] {
        linker.func_wrap(
            "panda",
            copy,
            |mut caller: Caller<'_, Option<Console<R, W>>>, offset: i32, length: i32| {
                let (data, state) = memory(&caller)?.data_and_store_mut(&mut caller);
                let bytes = console(state)?
                    .pending
                    .take()
                    .filter(|bytes| bytes.len() == length as u32 as usize)
                    .ok_or_else(|| Error::new("no matching input read"))?;
                data.get_mut(offset as u32 as usize..)
                    .and_then(|s| s.get_mut(..bytes.len()))
                    .ok_or_else(|| Error::new("input destination outside Panda memory"))?
                    .copy_from_slice(&bytes);
                Ok::<_, Error>(())
            },
        )?;
    }
    Ok(linker)
}

fn run<R: Read, W: Write>(
    bytes: &[u8],
    input: R,
    output: W,
    grants: Grants,
    profile: bool,
    sites: &mut [Value],
    generation: Option<generate::Generation>,
) -> Result<BTreeMap<String, u64>, Error> {
    if !grants.valid_network() {
        return Err(Error::new("invalid network grant"));
    }
    if !grants.valid_arguments() {
        return Err(Error::new("program arguments exceed the host limit"));
    }
    let bounded = generation.is_some();
    let mut config = wasmi::Config::default();
    config.consume_fuel(bounded);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes)?;
    // Keep the single-byte overflow probe exact for whole-stream readers.
    // Only line-oriented modules need lookahead across successive calls.
    let input = if module.imports().any(|i| i.name() == "stdin_line_size") {
        io::BufReader::new(input)
    } else {
        io::BufReader::with_capacity(0, input)
    };
    invoke(
        &engine,
        &module,
        Console {
            input,
            output,
            pending: None,
            grants,
            generation,
            worker: None,
        },
        profile,
        sites,
    )
}

// The compiled module can be shared. Every invocation owns a separate store,
// resource budget, codec, pending input and standard-operation buffers.
fn invoke<R: io::BufRead, W: Write>(
    engine: &Engine,
    module: &Module,
    console: Console<R, W>,
    profile: bool,
    sites: &mut [Value],
) -> Result<BTreeMap<String, u64>, Error> {
    let bounded = console.generation.is_some();
    let worker = console.worker.is_some();
    let mut store = Store::new(engine, Some(console));
    if worker {
        store.set_fuel(worker::FUEL)?;
        store.limiter(|state| &mut state.as_mut().unwrap().worker.as_mut().unwrap().memory);
    }
    if bounded {
        store.set_fuel(generate::FUEL)?;
        store.limiter(|state| &mut state.as_mut().unwrap().generation.as_mut().unwrap().limits);
    }
    let codec = json::Shared::default();
    let linker = linker(engine, codec.clone())?;
    let instance = linker
        .instantiate(&mut store, module)?
        .ensure_no_start(&mut store)?;
    if let Ok(start) = instance.get_typed_func::<(), i32>(&store, "_start") {
        let tag = start.call(&mut store, ())?;
        if tag != 0 {
            let name = module
                .custom_sections()
                .find(|s| s.name() == "panda.failures")
                .and_then(|s| serde_json::from_slice::<BTreeMap<i32, String>>(s.data()).ok())
                .and_then(|mut names| names.remove(&crate::json::class(tag)))
                .ok_or_else(|| Error::new("unknown Panda failure tag"))?;
            let description = codec
                .lock()
                .map_err(|_| Error::new("JSON state unavailable"))?
                .describe(tag, &name);
            return Err(Error::host(EntryFailure(description)));
        }
    } else {
        instance
            .get_typed_func::<(), ()>(&store, "_start")?
            .call(&mut store, ())?;
    }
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
