//! Structured entry-point concurrency. A worker shares compiled code only.
//! No Panda value, reference or host buffer crosses an invocation boundary.
use super::{Console, Engine, Error, Module, invoke};
use crate::{Code, Diagnostic, Grants, INPUT_LIMIT, Span, ir};
use std::{
    io::{self, Read, Write},
    sync::mpsc::sync_channel,
    thread,
};
use wasmi::{StoreLimits, StoreLimitsBuilder};

pub(super) const FUEL: u64 = 25_000_000;
pub(super) const MESSAGE: usize = 1024 * 1024;
const MAX_LINES: usize = 65_535;

pub(super) struct Limits {
    pub memory: StoreLimits,
    host_bytes: usize,
}

impl Limits {
    fn new() -> Self {
        Self {
            memory: StoreLimitsBuilder::new()
                .memories(1)
                .memory_size(64 * 1024 * 1024)
                .trap_on_grow_failure(true)
                .build(),
            host_bytes: 32 * 1024 * 1024,
        }
    }
    pub fn charge(&mut self, n: usize) -> Result<(), Error> {
        self.host_bytes = self
            .host_bytes
            .checked_sub(n.saturating_add(1))
            .ok_or_else(|| Error::new("worker host byte budget exceeded"))?;
        Ok(())
    }
}

#[derive(Default)]
struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MESSAGE - self.0.len() {
            return Err(io::Error::other("worker output exceeds 1 MiB"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Execution profile for a single isolated entry invocation.
#[derive(Debug, Copy, Clone)]
pub enum WorkerHost {
    Batch,
    Serve,
}

impl WorkerHost {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Batch => "batch",
            Self::Serve => "serve",
        }
    }

    /// Preflight and execution share the same entry contract and Wasm checks.
    pub(crate) fn compile(self, program: &ir::Module, at: Span) -> Result<Vec<u8>, Diagnostic> {
        let effect = match self {
            Self::Batch => "Console",
            Self::Serve => "Http",
        };
        let entry = program.require_entry()?;
        let declared = &program.functions[entry].effects;
        if declared.len() != 1 || !declared.contains(effect) {
            return Err(at
                .issue(
                    Code::ENTRY,
                    format!(
                        "{} worker main must declare only 'uses {effect}'",
                        self.name()
                    ),
                )
                .with(serde_json::json!({
                    "host": self.name(), "requiredEffects": [effect], "declaredEffects": declared
                })));
        }
        crate::emit_checked(program, false)
    }
}

pub(super) struct Worker {
    engine: Engine,
    module: Module,
}
impl Worker {
    fn new(program: &ir::Module, host: WorkerHost) -> Result<Self, Error> {
        let bytes = host
            .compile(program, Span { start: 0, end: 0 })
            .map_err(|e| Error::new(e.message))?;
        let mut config = wasmi::Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, &bytes[..])?;
        Ok(Self { engine, module })
    }
    pub fn run(&self, input: &[u8], grants: Grants) -> Result<Vec<u8>, Error> {
        if input.len() > MESSAGE {
            return Err(Error::new("worker input exceeds 1 MiB"));
        }
        let mut output = Output::default();
        invoke(
            &self.engine,
            &self.module,
            Console {
                input,
                output: &mut output,
                pending: None,
                grants,
                generation: None,
                worker: Some(Limits::new()),
            },
            false,
            &mut [],
        )?;
        Ok(output.0)
    }
}

/// A compiled program for independent, bounded Console messages.
pub struct Batch(Worker);

impl Batch {
    pub fn new(program: &ir::Module) -> Result<Self, Error> {
        Worker::new(program, WorkerHost::Batch).map(Self)
    }

    /// One invocation per line. Join every worker before returning. Output is
    /// staged in input order, so neither timing nor partial work is observable.
    pub fn execute(&self, input: impl Read, workers: usize) -> Result<Vec<u8>, Error> {
        if !(1..=32).contains(&workers) {
            return Err(Error::new("expected 1 through 32 workers"));
        }
        let text = crate::input::read_text(input)
            .ok_or_else(|| Error::new("expected up to 16 MiB of UTF-8 input"))?;
        let lines: Vec<_> = text.lines().take(MAX_LINES + 1).collect();
        if lines.len() > MAX_LINES {
            return Err(Error::new("batch exceeds 65535 lines"));
        }
        if lines.is_empty() {
            return Ok(vec![]);
        }
        let workers = workers.min(lines.len());
        let stopped = || Error::new("batch worker stopped");
        thread::scope(|scope| {
            let mut pool = vec![];
            for i in 0..workers {
                let (send, receive) = sync_channel::<&str>(1);
                let (finish, collect) = sync_channel(1);
                thread::Builder::new()
                    .name(format!("panda-batch-{i}"))
                    .spawn_scoped(scope, move || {
                        for line in receive {
                            let result = self
                                .0
                                .run(line.as_bytes(), Grants::default())
                                .map_err(|e| e.to_string());
                            if finish.send(result).is_err() {
                                break;
                            }
                        }
                    })
                    .map_err(|e| Error::new(e.to_string()))?;
                pool.push((send, collect));
            }
            let mut output = Vec::new();
            for (round, group) in lines.chunks(workers).enumerate() {
                for ((send, _), line) in pool.iter().zip(group) {
                    send.send(line).map_err(|_| stopped())?;
                }
                for (index, (_, receive)) in pool.iter().take(group.len()).enumerate() {
                    let completed = receive.recv().map_err(|_| stopped())?.map_err(|e| {
                        Error::new(format!("line {}: {e}", round * workers + index + 1))
                    })?;
                    if completed.len() > INPUT_LIMIT - output.len() {
                        return Err(Error::new("batch output exceeds 16 MiB"));
                    }
                    output.extend(completed);
                }
            }
            Ok(output)
        })
    }
}

/// Reuse one checked service across host threads. A failure discards any
/// response staged by that request and leaves other requests untouched.
pub struct HttpService(Worker);

impl HttpService {
    pub fn new(program: &ir::Module) -> Result<Self, Error> {
        Worker::new(program, WorkerHost::Serve).map(Self)
    }

    pub fn handle(
        &self,
        method: &str,
        target: &str,
        body: String,
    ) -> Result<crate::HttpResponse, Error> {
        if body.len() > MESSAGE || method.len() > 16 || target.len() > 8192 {
            return Err(Error::new("request exceeds worker limits"));
        }
        let exchange = crate::HttpExchange {
            method: method.into(),
            target: target.into(),
            body,
            reply: Default::default(),
        };
        let reply = exchange.reply.clone();
        self.0.run(
            &[],
            Grants {
                http: Some(Box::new(exchange)),
                ..Grants::default()
            },
        )?;
        reply
            .lock()
            .map_err(|_| Error::new("HTTP reply unavailable"))?
            .take()
            .ok_or_else(|| Error::new("main returned without an HTTP response"))
    }
}
