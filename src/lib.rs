//! The Panda 0.1 compiler.
#![forbid(unsafe_code)]

pub mod ast;
mod diagnostic;
mod lexer;
mod parser;

pub use diagnostic::{Diagnostic, Span};
pub use parser::parse;
