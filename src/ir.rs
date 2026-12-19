//! Checked Panda expressions with indexed locals and resolved call targets.

use crate::ast::{Op, Type};
use std::fmt;

#[derive(Debug)]
pub struct Module {
    pub functions: Vec<Function>,
    pub script: Function,
}

#[derive(Debug)]
pub struct Function {
    /// Parameters occupy the first slots, followed by block-local bindings.
    pub locals: Vec<Type>,
    pub params: usize,
    pub mutable_params: Vec<usize>,
    pub result: Type,
    pub fails: bool,
    pub body: Block,
}

pub type Block = Vec<Expr>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Value(Type),
    Fallible(Type),
    Never,
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(t) => write!(f, "{t:?}"),
            Self::Fallible(t) => write!(f, "Result[{t:?}, Overflow]"),
            Self::Never => write!(f, "Never"),
        }
    }
}

#[derive(Debug)]
pub struct Expr {
    pub ty: Ty,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy)]
pub enum Target {
    Print,
    Function(usize),
}

#[derive(Debug)]
pub enum Kind {
    Int(i64),
    Bool(bool),
    Array(Vec<i64>),
    Unit,
    Get(usize),
    Set(usize, Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Call {
        target: Target,
        args: Vec<Expr>,
        writes: Vec<usize>,
    },
    Loop {
        control: Loop,
        body: Block,
        otherwise: Block,
    },
    Break(Option<Box<Expr>>),
    Continue,
    If {
        condition: Box<Expr>,
        then: Block,
        otherwise: Block,
    },
    Try(Box<Expr>),
    Fail,
    Match {
        value: Box<Expr>,
        slot: Option<usize>,
        ok: Block,
        err: Block,
    },
}

#[derive(Debug)]
pub enum Loop {
    Forever,
    While(Box<Expr>),
    For(usize, Box<Expr>),
}
