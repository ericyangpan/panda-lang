//! The Panda 0.1 compiler.
#![forbid(unsafe_code)]

pub mod ast;
mod diagnostic;
mod lexer;
mod parser;

pub use diagnostic::{Diagnostic, Span};
pub use parser::parse;

mod check;
pub mod ir;

/// Resolve all signatures, then check every body and the script without executing it.
pub fn check(source: &str) -> Result<ir::Module, Diagnostic> {
    check::lower(&parse(source)?)
}
