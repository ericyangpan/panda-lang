//! The Panda compiler, WebAssembly host and native code generator.
#![forbid(unsafe_code)]

pub mod ast;
mod bindings;
mod check;
mod constant;
mod decimal;
mod derive;
mod diagnostic;
mod effects;
mod format;
#[cfg(test)]
mod frontend_tests;
mod host;
mod identifier;
mod input;
pub mod ir;
mod json;
mod lexer;
pub mod llvm;
pub mod native;
mod numbers;
mod ownership;
mod parser;
pub mod pil;
pub mod project;
mod records;
#[cfg(test)]
mod sdk_audit;
mod sets;
mod stack;
mod standard;
mod transport;
mod unicode;
mod wasm;

pub use diagnostic::{Code, Diagnostic, Span};
pub use host::{
    Batch, EntryFailure, HttpService, MemoryTrace, execute, execute_profiled, execute_with_grants,
    execute_with_input,
};
pub use input::{Grants, HttpExchange, HttpResponse, INPUT_LIMIT};
pub use parser::parse;

fn nfc(text: &str) -> std::borrow::Cow<'_, str> {
    icu_normalizer::ComposingNormalizer::new_nfc().normalize(text)
}

/// Resolve all signatures, then check every body without executing it.
pub fn check(source: &str) -> Result<ir::Module, Diagnostic> {
    lower(source, true)
}

fn lower(source: &str, last_use: bool) -> Result<ir::Module, Diagnostic> {
    let mut module = check::lower(&parse(source)?)?;
    ownership::validate(&mut module, last_use)?;
    Ok(module)
}

/// Compile a single UTF-8 source file and validate the resulting module.
/// No module instantiation or host I/O occurs here.
pub fn compile(source: &str) -> Result<Vec<u8>, Diagnostic> {
    compile_with_profile(source, false)
}

/// Compile a module with optional allocation and copy counters. Profiling
/// exports extra globals and is disabled for ordinary build artifacts.
pub fn compile_with_profile(source: &str, profile: bool) -> Result<Vec<u8>, Diagnostic> {
    compile_configured(source, profile, true)
}

/// Turn off automatic last-use transfers to measure their effect on the
/// same program. Explicit moves and all ownership checks remain enabled.
pub fn compile_configured(
    source: &str,
    profile: bool,
    last_use: bool,
) -> Result<Vec<u8>, Diagnostic> {
    let module = lower(source, last_use)?;
    module.require_entry()?;
    emit_checked(&module, profile)
}

fn emit_checked(module: &ir::Module, profile: bool) -> Result<Vec<u8>, Diagnostic> {
    crate::stack::run(module.deep, || {
        crate::pil::verify(module, "wasm")?;
        module.require_wasm()?;
        validate(wasm::emit(module, profile))
    })
}

fn validate(bytes: Vec<u8>) -> Result<Vec<u8>, Diagnostic> {
    wasmi::Module::validate(&wasmi::Engine::default(), &bytes).map_err(|error| {
        Span { start: 0, end: 0 }.issue(Code::BACKEND, format!("Wasm validation failed: {error}"))
    })?;
    Ok(bytes)
}

/// Compile a single file with per-operation Wasm memory counters. The path
/// labels source ranges in the report and is never opened by the host.
pub fn trace(source: &str, path: &str, last_use: bool) -> Result<MemoryTrace, Diagnostic> {
    MemoryTrace::new(
        &lower(source, last_use)?,
        last_use,
        |span| serde_json::json!({"file":path,"startByte":span.start,"endByte":span.end}),
    )
}
