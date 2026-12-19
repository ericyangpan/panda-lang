//! The Panda compiler and its minimal WebAssembly host.
#![forbid(unsafe_code)]

pub mod ast;
mod check;
mod diagnostic;
mod effects;
mod host;
pub mod ir;
mod lexer;
mod ownership;
mod parser;
mod records;
mod wasm;

pub use diagnostic::{Code, Diagnostic, Span};
pub use host::execute;
pub use parser::parse;

/// Resolve all signatures, then check every body and the script without executing it.
pub fn check(source: &str) -> Result<ir::Module, Diagnostic> {
    let module = check::lower(&parse(source)?)?;
    ownership::validate(&module)?;
    Ok(module)
}

/// Compile a single UTF-8 source file and validate the resulting module.
/// No module instantiation or host I/O occurs here.
pub fn compile(source: &str) -> Result<Vec<u8>, Diagnostic> {
    let bytes = wasm::emit(&check(source)?);
    wasmi::Module::validate(&wasmi::Engine::default(), &bytes).map_err(|error| {
        Span { start: 0, end: 0 }.issue(Code::BACKEND, format!("Wasm validation failed: {error}"))
    })?;
    Ok(bytes)
}
