//! Syntax before name resolution. Names and operations retain their source spans.

use crate::Span;

#[derive(Debug)]
pub struct Module {
    pub functions: Vec<Function>,
    pub script: Block,
}

#[derive(Debug)]
pub struct Function {
    pub name: Name,
    pub params: Vec<Parameter>,
    pub result: Type,
    pub fails: bool,
    pub console: bool,
    pub body: Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    ArrayInt,
    Int,
    Bool,
    Unit,
}

#[derive(Debug, Clone)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

pub type Block = Vec<Expr>;

#[derive(Debug)]
pub struct Expr {
    pub kind: Kind,
    pub span: Span,
}

#[derive(Debug)]
pub enum Kind {
    Int(i64),
    Bool(bool),
    Array(Vec<i64>),
    Unit,
    Name(Name),
    Call {
        marker: Option<Span>,
        name: Name,
        args: Vec<Argument>,
    },
    Binary {
        op: Op,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Try(Box<Expr>),
    Fail,
    Assign {
        mutable: bool,
        name: Name,
        value: Box<Expr>,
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
    Match {
        value: Box<Expr>,
        binding: Option<Name>,
        ok: Block,
        err: Block,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Less,
    Greater,
    Equal,
}

#[derive(Debug)]
pub enum Loop {
    Forever,
    While(Box<Expr>),
    For(Name, Box<Expr>),
}

#[derive(Debug)]
pub struct Parameter {
    pub mutable: bool,
    pub name: Name,
    pub ty: Type,
}

#[derive(Debug)]
pub struct Argument {
    pub marker: Option<Span>,
    pub value: Expr,
}
